# orts Design Doc

orts は宇宙機シミュレーション (軌道力学 + 姿勢力学) を対象とした数値計算・数値最適化プラットフォーム。

> このドキュメントは設計の **why** (意図、制約、トレードオフ、採らなかった代替案、不変条件) を記述する。
> 現状の構造 (what) は [ARCHITECTURE.md](ARCHITECTURE.md)、未実装の計画は [ROADMAP.md](ROADMAP.md) を参照。

## データモデル

Rerun (https://rerun.io/) のデータフォーマット設計を参考に、ECS (Entity-Component-System) ベースのデータモデルを採用する。

- **Entity**: 階層パスで識別されるオブジェクト (例: `/world/celestial_body/earth`, `/world/sat/iss`)
- **Component**: データの最小単位 (`Position3D`, `Velocity3D` など)
- **Archetype**: Component のバンドル (`OrbitalState`, `CelestialBody` など)

1 つのデータに複数のタイムライン (シミュレーション時刻、ステップ番号、壁時計、カスタム) を紐付けられる。
天体パラメータのような static data はタイムラインを持たず、全時刻で有効とする。

デフォルトの保存形式は Rerun の `.rrd` フォーマット (Apache Arrow IPC ベース、MIT/Apache 2.0 デュアルライセンス) とする。
Rerun SDK を logging-only モードで使用することで、Rerun Viewer からの再解析やクエリも可能にする。

### entity path の規約

記録したものが何であるかは、entity path の `/world/` の直後の segment で決める。

| path | 扱い |
|---|---|
| `/world/sat/<id>` とその下 | 衛星 |
| `/world/celestial_body/<id>` とその下 (例: `/world/celestial_body/moon`) | 天体 |
| それ以外 (例: `/world/ref/...`, `/world/analysis/...`) | 種別なし。軌跡だけを描く |

- 名前では判定しない。`/world/moon` のように天体を直下に置くと、読む側が既知の天体の一覧と照合することになり、一覧に無い天体 (Phobos など) を天体として扱えない。最後の segment で照合する方法は、区間ごとに分けた `/world/celestial_body/moon/outbound` も見落とす
- 種別を表す metadata は `.rrd` にも CSV にも持たない。path と metadata の 2 箇所に種別を書くと、食い違ったときにどちらが正しいのか判断できない
- 天体の id は小文字で書く。`# central_body` や viewer の天体定義と同じ綴りになる

### CSV

`orts run --format csv` と `orts convert` は同じ writer を使い、同じ形式の CSV を書く。

- **記録した entity をすべて書く**: 時系列を持つ entity は、衛星でも天体でも解析値でも書き出す。`convert` が一部だけを選ぶと、`.rrd` に入っているものが変換の過程で黙って消える。時系列を持たない entity (静的な値だけの中心天体など) には書く行がない
- **形式は 1 つ**: 1 列目は常に `entity` で、値は entity path 全体。衛星が 1 機のときだけ列を省く形式は、読む側が列の位置を場合分けすることになるので採らない
- **区切り文字を含む path は引用符で囲む**: 衛星の id にはカンマも引用符も使えるので、含む path は RFC 4180 の規則で囲む。囲まずに書くと、その行の値がすべて 1 列ずれる
- **列は全 entity の和集合**: ある entity が持たない値は空欄にする。0 を書くと測定値と区別できない。位置だけを記録した entity の速度も空欄になる
- **軌道要素は衛星だけに書く**: 中心天体の μ で計算するので、天体や参照軌道の行では意味を持つとは限らない

## CLI

CLI はサブコマンド構造 + CWD の orts.toml 自動検出とし、シミュレータ単体の E2E テスト境界として機能させる。
サブコマンドとオプションの一覧は `--help` を参照。

姿勢を扱うかどうかは config から動的に切り替える。
attitude config (慣性テンソル、質量) がなければ OrbitalSystem、あれば SpacecraftDynamics を使う。
軌道のみのユーザーに姿勢の複雑さを見せないための設計判断である。

## crate 構成の方針

crate の一覧と依存レイヤは [ARCHITECTURE.md](ARCHITECTURE.md) と [README.md](README.md) を参照。
arika と tobari の詳細設計はそれぞれの [`arika/DESIGN.md`](arika/DESIGN.md) / [`tobari/DESIGN.md`](tobari/DESIGN.md) にある。

- **命名規約**: orts 固有の crate は `orts-` prefix、ディレクトリ名は prefix なし。汎用的な独立ライブラリには固有名を付ける (arika, utsuroi, tobari, uneri)
- **依存制約**: arika と utsuroi は workspace 内の他 crate に依存しない。tobari は arika のみに依存し、地球周辺環境モデルとして独立性を維持する。依存は常に一方向 (基盤 → 環境 → シミュレーション → アプリ)
- **crate 追加の方針**: crate 数の増加を避け、必要になったら切り出す。spacecraft 型を独立 crate にせず orts に含めたのはこの判断による
- **公開 API の正規パス**: モデル関連の公開 API (`Model`, capability traits, `ExternalLoads`) は `orts::model` を正規のインポートパスとして安定化させる

## 力学アーキテクチャ

### Capability-based Model trait

モデル (摂動力、トルク、スラスタ等) は統一 `Model<S: HasFrame>` trait で表現する。
モデルは state の capability trait (`HasFrame`, `HasOrbit`, `HasAttitude`, `HasMass`) を generic bound で宣言し、bound を満たす全ての system で直接使える。
旧設計 (ForceModel / TorqueModel / LoadModel の 3 本立て) では system 間でモデルを載せ替える際にアダプタが必要で、capability bound はこれを不要にする。

- 慣性系は `HasFrame::Frame` として state に一度だけ宣言し、`HasOrbit` と `HasAttitude` が supertrait として共有する。「orbit は `Gcrs`、attitude は `SimpleEci`」という食い違った宣言は書けない。quaternion の成分は基準 frame に依存し、`SimpleEci` と `Gcrs` は 2024 epoch で 484 秒角ずれるため、この一致は数値の意味そのものを守る
- `eval` の返り値は `ExternalLoads<S::Frame>`。loads の frame は state の frame から来るので、model 側に独立した frame パラメータは無く、「state を読んだ frame と loads を返す frame が異なる」という組み合わせは型として書けない
- **dispatch**: 「このモデルがこの system で使えるか」は capability bound によりコンパイル時に判定する。一方、異種モデルの collection (`Vec<Box<dyn Model<S>>>`) は動的 dispatch とする。ホットパスは ODE 内部ループ (axpy/scale) であり、モデル評価の vtable コストは無視できるため。性能が問題になれば静的 dispatch パスを後から追加できる

### 状態と system の 3 軸

力学の構成は直交する 3 軸で考える。

- **plant**: OrbitalSystem (軌道 6D) / AttitudeSystem (姿勢 7D) / SpacecraftDynamics (結合 14D) を排他的に選択する
- **state extension**: RW 角運動量やジンバル角のような、力学バックリアクションを持つ内部状態 (StateEffector) は `AugmentedState<S>` で ODE 状態を plant 型の外側から拡張する。plant 型は変更しない。名前付きサブステート (AuxRegistry) で raw indexing を局所化する
- **multi-spacecraft regime**: 複数衛星は独立 (各グループが最適 dt) / 同期 (共通同期点で状態交換) / 結合 (単一 ODE) の 3 レジームで扱う。レジーム遷移にはヒステリシスと最小滞留時間を入れ、チャタリングを防ぐ

状態ベクトルは monomorphization を優先する。
`Vec<f64>` ベースの動的状態も検討したが、ODE 内部ループがホットパスであるため棄却した。
可変 N (衛星分離、コンステレーション) は `GroupState<S: OdeState>` の `Vec<S>` で対応し、各衛星の内部演算は固定次元のまま保つ。
ランタイムの構成選択は enum で分岐し、内部は monomorphic に保つ。

### 積分と projection の契約

数値積分を続けると、状態が本来満たすべき制約からのずれが蓄積する (四元数のノルムが 1 からずれる等)。
このずれを制約面に戻す操作 (正規化、clamp) が `OdeState::project` で、いつ呼ぶかを契約として固定している。
制約が厳密解の不変量である限り、数値解の制約からのずれは局所誤差と同じ $O(h^{p+1})$ に留まるため、射影しても収束次数は落ちない (多様体上の ODE に対する標準の projection method。Hairer–Lubich–Wanner, Geometric Numerical Integration, IV.4)。
projection が必要なのは、四元数のように表現自体が制約を持ち、ずれが secular に蓄積する state だけであり、default は no-op。
一方で呼ぶ位置が揺れると、以下のように適応刻みの判定やシンプレクティック性が壊れる。

- 各積分器は「採用したステップの結果」に対してのみ、callback や event 判定に渡す直前に一度だけ project を呼ぶ。reject された候補や RK の中間 stage には呼ばない
- 適応解法の accept/reject 判定は projection 前の生の候補で行う。誤差推定は生の候補に対して計算された量なので、projection 後の状態と組み合わせると判定が非一貫になる
- 戻り値 `Projection::{Unchanged, Changed}` は「実際に状態を書き換えたか」を表す。FSAL (前ステップ終端の微分を次ステップ先頭で再利用する最適化) は状態がそのまま持ち越されることが前提なので、Changed ならキャッシュした微分を破棄する。複合 state は子の結果の OR を返す
- Yoshida (高次シンプレクティック) には汎用 projection を適用しない。正規化や clamp はシンプレクティック写像ではなく、substep の合成の間に挟むと手法の狙いである構造保存が壊れる。そのため projection を持たない Verlet kernel を合成し、Störmer-Verlet 単体は full step の末尾で project を呼んで他の積分器と契約を揃える

### 状態が決める境界 (root event) の契約

既知の時刻で起きる不連続 (燃焼窓の端) は segment に刻めば厳密に扱えるが、状態が決める境界
(RW の飽和、推進剤の枯渇) は時刻が事前に分からない。これを積分の途中で見つけて刻むのが root
event で、既存の終了 event (`ControlFlow` を返す checker、受理したステップの終点だけを見る) とは
別の契約を持つ。

- 境界は符号付きの連続関数 $g(t, y)$ で表す。交差の向き (rising / falling / either / reversal) と、境界に
  着いたら止まるか (terminal) 続けるか (non-terminal) を event 自身が決める
- 交差の判定は projection 前の生の候補で行う。projection は制約面に戻す操作なので、符号変化を
  消してしまうことがある
- reversal は「量が向きを変えた」ことを表す event 用で、0 から離れる動きを数えない。margin が
  尽きる event と違い、0 に置かれた値が動き出すのは向きの変化ではない。walk の開始状態がそれに
  なりうる (指令に追従する前の、実現トルクが 0 の motor)。0 に到達する動きは数えるので、step の
  終端がちょうど零点に載る場合にも取りこぼさない。**この event には義務が 1 つ増える: 0 から
  始まってその step の内側で向きを変える step を探索させない。** $g = t(0.5-t)$ を $[0,1]$ で見ると
  両端は $(0, -0.5)$ で、0 からまっすぐ落ちる $g = -0.5t$ と同じ組になる。判定は両端しか読まないので、
  どちらか一方の読み方を選ぶしかない (either は逆側の選択で、離脱を root として報告する)
- **探索の間、離散モードは root 前のまま凍結する。** 飽和などでモードが境界で変わる系を、確定
  済みの始点から幅を変えて再計算すると、RK のステージ間でモードが混ざり、二分探索は誤った時刻に
  収束する。$y' = 1\ (y < 1)$、$y' = 0\ (y \ge 1)$、$g = y - 1$ で測ると、境界までの残り
  $r = 1 - y_0$ に対して二分探索が返す刻みは $w = 6r/5$ で、到達時刻を $0.2r$ だけ遅く報告する。
  RK4 の第 4 ステージは $y_0 + w k_3$ を評価するので、$w = r$ の時点でそこが境界上にあり、
  そのステージの速度が 0 になって 1 ステップの前進が $5w/6$ に留まるためである
  ($dt = 0.05$ から $1.0$ まで 8 通りで実測、誤差は全て $0.2r$)。凍結するのは離散モードだけで、
  連続的な state feedback は毎ステージ評価したままにする
- **1 つのステップが含んでよい符号変化は、各 event の値について、向きを問わず 1 回まで。**
  複数の event がそれぞれ同じステップで符号を変えるのは許す (同時 root の群がそれである)。 検出はステップの始点の値と
  試行の終点の値を比べるだけなので、2 回含むと符号差が消えて何も報告されず、3 回以上では判定が
  時刻について単調でなくなる。$g = (t-0.2)(t-0.4)(t-0.8)$ を $[0, 1]$ で見ると、最初の試行 $0.5$ が
  始点と同符号になり、$0.2$ と $0.4$ を捨てて $0.8$ に収束する (実測)。数える向きの交差が 1 つでも、
  途中で反対向きに横切って戻れば符号変化は 2 回なので同じことが起きる。呼び出し側が刻みを制限して
  1 ステップに 1 回へ収める。探索側からは検査できない
- ただし、値が尽きて戻るまでが 1 ステップに収まる event も、**別の event の交差を絞り込む過程で
  その負の区間に入る幅を試せば見つけられる**。二分探索が試した各幅で始点との符号差を読み、差が
  生じている event を候補に加え、$lo = 0$ に戻して探索し直す。試した幅すべてを読むのは、探索が
  零点の後側で止まるためである: 許容 $10^{-3}$ で $0.4 - t$ の零点を探すと $0.400390625$ で止まり、
  $(t-0.2)(t-0.4001)$ はそこでは正に戻っている ($0.25$ の試行で bracket される)。報告するのは最終的な
  幅で交差する event だけなので、短くした区間の外にある交差は hit に残らない。候補は 1 回の探索の
  あいだ増やすだけにする: 件数で判定すると、ある event が候補から外れて別の event が入る場合を
  取りこぼす ($a = 0.8 - t$、$b = (t-0.2)(t-0.9)$、$c = (t-0.1)(t-0.3)$ を $[0,1]$ で見ると、
  候補は $\{a\} \to \{a,b\} \to \{a,b,c\}$ と増えるが、$b$ を $0.2$ で求めた時点で $a$ は交差しなく
  なるため、件数は 2 のまま変わらない)。負の区間に入る幅を一度も試さなければ候補は増えないので、
  1 ステップに 1 回の義務は残る。パスは event 数で打ち切れる: $k$ 番目のパスは候補が $k$ 個以上あるので、
  最後のパスでは全 event が候補で追加は起きない
- 局所化は、確定済みの始点から幅を変えて再計算する二分探索で行う。adaptive solver の補間多項式は使わない。
  再計算した候補なら solver 自身の誤差判定を通せる。
  探索中は projection も callback もモード変更も走らせない。adaptive では探索の候補についても
  誤差判定する。探索の候補が刻み幅制御に混ざらないようにする
- 再検出の抑止は event ごとに状態を持つ。境界面に沿って動く制約では root の直後も $g \approx 0$
  なので、「直前の 1 つ」を覚える形では複数の同時飽和を扱えない。$|g|$ の幅を時間 tolerance から
  導くことはしない (単位が違う)
- 同時に見つかった root は群として返す。処理の順序は呼び出し側が与える優先度で決め、同順位は安定な
  ID 順にする。勾配の大きさで決めない
- 既知の segment 終端は厳密な上限として扱う。近いだけの root をそこへ吸着させない
- 非有限な $g$、不正な tolerance、収束しない探索はエラーとして返し、未確定の状態を公開しない
- 固定刻みの Verlet / Yoshida では、公開する状態・callback・再検出について同じ契約を満たせるが、
  幾何的な性質は保証できない。root のために刻みを縮めると合成の対称性が崩れる。root event API は
  まず `Integrator` を実装する solver (RK4 / DP45 / DOP853) の stepper に置く。Verlet / Yoshida は
  専用ループを持つので未対応
- **event の個数は実行時に決まってよい。** 利用者の event 数はホイール数や thruster 数、つまり設定で
  決まる。探索の作業領域は event ごとの slot にまとめ、呼び出し側が所有する領域を借用する
  (`&[&dyn RootEvent]` と `&mut [RootSlot]`)。alloc は要求しない
- **有効な event はモードで切り替える。** 一方向拘束では「境界への到達」と「拘束の解除」が別の event で、
  拘束していない間は解除を見る意味がない。無効な event は値を評価しない。無効な event の値を定数に
  置き換える形は採らない (有効化した瞬間の値の跳びを交差と誤認する)。切り替えはこのループの呼び出しの外で
  だけ行い、切り替えた event の guard は再武装する。既に有効な event を有効化するのは何もしない
- **root で終わったステップでは callback を呼ばない。** 境界で確定した state は、呼び出し側がモードの
  更新と境界の補正を済ませるまで最終ではない。呼び出し側は `RootOutcome::Roots` を受けて処理し、
  記録はその後に行う (state は stepper から読める)。呼び出し側の終了判定 (衝突・大気圏突入) も同じ扱いで、
  刻み始める state と確定した通常ステップでは聞き、境界では聞かない
- **1 ステップの途中でだけ成り立つ条件は、補間した state を一定間隔で見て拾う。** 終了判定 (衝突・大気圏突入) と
  地上局の可視判定をステップの終わりだけで行うと、検出できるかどうかが刻み幅、つまり tolerance と出力間隔で
  決まる。低軌道の DOP853 の 1 ステップは数分あり、4 分の可視や高度 100 km 未満の区間がその中に収まる。
  `sample_every` を指定した adaptive stepper は、時刻が間隔の整数倍になる点の state を solver の補間多項式
  (DP45 は 4 次、DOP853 は 7 次) から作り、projection してから callback と終了判定に渡す。間隔より長く続く
  条件は必ず見つかる
  - 時刻は $t = 0$ から数える。区間の切り方 (出力境界、segment) で標本の時刻が動かないようにする
  - 積分のステップは変えない。刻み幅に上限を付ける方法だと、出力間隔を長くして得た速さが失われる
  - 終了判定が途中の state で成立したら、その state と時刻で止まる。後ろにある root は報告しない
  - root でステップが短くなったときも、受理したステップ全体の補間を使う。root はその中にある
  - RK4 は補間多項式を持たないので対象外。刻み幅は利用者が決めた `dt` である

非 terminal な root の後は、呼び出し側が state とモードを更新してから積分を再開する。境界の処理は
順序が決まっている: 旧モードのまま局所化 → 同時 root の適用と保存量の補正 → 同時刻の指令変更 →
即時遷移をモードが整合するまで → RHS キャッシュの破棄 → 確定した state の観測。
[#446](https://github.com/sksat/orts/issues/446) の 3 分類のうち、RW 飽和と推進剤の枯渇がこの
契約の利用者になる。

### 伝播を開始する state の契約

境界を持つ系は、渡された state を「自分の拘束で伝播を開始できる state か」で判定する
(`HasBoundaries::validate_boundary_walk_start`、既定は `Ok(())`)。判定は目標時刻まで刻むループ
(`walk_to_target`) の入口で 1 度、最初の境界処理より前に行う。

- **判定を derivatives に置かない。** 探索は交差の向こう側を意図的に試すので、試行 state は
  境界の外でも評価できなければならない。判定できるのは、呼び出し側が確定させた「刻み始める state」だけ
- **拒否する。補正しない。** 下限を割った質量を境界処理で床まで上げると、入力に無かった質量が増える
  (dry mass 100 kg に対し 99.5 kg の state を渡すと 100 kg になる、実測)。RW の上限超過は超過分を
  body に返すので保存量は壊れないが、利用者が与えた角速度を無言で変える。どちらも拒否する
- **入力の誤りは `Result`、実装の契約違反は panic。** 手組みや復元データの値・長さ・モードは回復
  可能な入力エラーで、このループがエラーとして返す。登録していない mode を宣言するような実装側の誤りは
  panic のまま (`check_declared_modes`)
- **「全境界の値が非負」を条件にしない。** 境界上にいて `Free` な state や、指令で解除された直後の
  state は正当である。判定は各 effector が自分の拘束の意味で行う: プールなら質量とモードの整合
  (質量 > dry mass なら `Free`、ちょうどなら `Lower`、下回れば拒否)、RW なら角運動量が上限の内側に
  あること。丸めの許容も拘束ごとに決める
- **構造の検査も同じ入口で行う。** `aux` と `modes` の長さが registry と一致すること、`aux_bounds` が
  aux と対応することは、境界を評価する前に見る
- **伝播の呼び出しごとに走る。** segment ごとに 1 度で、導関数の評価ごとではない。run の途中で state を
  差し替える経路 (serve の state 書き換え) もこれで覆われる
- **判定するのは「呼び出し側が渡した state」である。** 自分の伝播が作った state は受け付けなければ
  ならない (segment ごとの入口で毎回聞くので、直前に自分が積分した state を拒否する系は自己矛盾で
  ある)。scheduler の KDK kick のように呼び出し側が walk の外で state を動かす場合は、動かした先を
  聞く — 次の walk の前と、state を返す前の両方である。kick が run の最後の操作になることがあり、
  そこで不正になった state は誰も伝播しないので、返す前に聞かなければ報告されない

### RW の飽和を一方向拘束として扱う

飽和したホイールは、角運動量の上限で理想化した一方向拘束にある。保持している間、ホイール自身の
$dh/dt$ は 0 で、body に返る反作用トルクも 0 になる。ただしホイールが持っている角運動量は消えないので、
ジャイロ結合の項 $-\omega \times H_{RW}$ は残る。モータトルクを 0 に潰す形では、この項まで
一緒に落ちてしまう。

拘束の解除は、拘束がなければ実現していた $dh/dt$ (モータの指令トルク、応答遅れがある構成では
その実現値) の符号で判定する。拘束後のトルクは定義上 0 なので、それで判定すると解除条件が永久に
満たされない。

この物理を上の契約に載せるために、orts 側は次の形を採る。

- **離散モードは state が持つ** (`AugmentedState::modes`、値は `Free` / `Upper` / `Lower`)。
  RHS の中の比較でモードを決めると、探索が刻み幅を変えて再計算する途中でモードが変わり、上の
  $0.2r$ の遅れが出る。state に置き、積分の中では誰も書き換えない
- **境界の値は導関数と同じ segment で読む。** segment の間だけ値を保持する部分 (指令された燃焼、
  保持された throttle) は segment の始点について答えるので、segment を渡さずに境界の値を読むと、
  評価している state が経験していない切替の向こう側の値を見る。段差のある root 関数は、探索が
  誤った側に収束するか、局在化に失敗する
- **モードを動かす境界の値は残余である。** 境界の手前で正、境界上でちょうど 0、越えると負にする。
  到達は残余が尽きる向きの 1 方向で、上がって境界に入る量は符号を反転して書く。越えた側が 1 つに
  決まるので、「刻み始める state が既に境界を越えている」場合 (探索では見つけられない) を判定できる。
  **判定は「負なら越えている」で、幅を持たせない**: 負であればそこから先も負のままで、報告できる
  符号変化は残っていないので、幅の内側を見送ると state はその境界の外を走り続ける。effector が
  申告する幅が抑えるのは、既に局在化した root の 2 度目の報告 (探索側の guard) である。
  ちょうど 0 は境界上であって越えてはいない (上限で静止したホイールは到達と解除の残余が同時に 0 で、
  これを交差と読むとモードが往復する)
- **step を割るだけの境界は残余ではない。** モードも state も動かさない境界 (`mode_after` が `None`)
  の値は、零点が「割る時刻」になる rate である。両方の符号が通常の state で、越えた側というものが
  ない。だから開始時の「既に越えている」判定からは外し、交差は reversal で数える。settle は何も
  動かさずに戻る
- **境界は effector が申告する。** ホイール 1 つにつき到達 2 つ (上限・下限) と解除 1 つで、
  値はそれぞれ残余 $h_{max} - h$、$h + h_{max}$、$\nu$ である。1 次遅れのあるホイールは 4 つめとして
  角運動量の増減が切り替わる時刻を申告し、その値は実現トルク (= $dh/dt$) で、零点が割る時刻である。
  aux と mode のどこに自分のブロックがあるかを知っているのは effector を持つ系なので、系が申告を
  平坦化して `DeclaredBoundary` にまとめる
- **walk は、自分の system が拒否する状態を返さない。** 開始状態の検査
  (`validate_boundary_walk_start`) を、返す直前の状態にも通す。呼び出し側はその状態を先へ伝播するので、
  system が拒否する状態は誰も使えない。報告 (`BoundaryWalkError::ProducedRejected`) はその状態を作った
  span を名指しする。次の呼び出しに任せると、原因の span から離れた場所で理由が出る。observer は walk が刻んだ step を
  報告するもので、この検査の前に走る: 拒否された state も observer は見ており、その state は
  エラーの根拠として残る (群が保つのは直前に通った state である)。到達する例は 3 つ:
  持っている遅れに対して step が粗すぎる span (step の内側で評価される rate が両端にない符号を取り、
  上限を越える分だけを止める保持を通る)、探索が報告できない交差を含む span (1 step に 1 つの境界の値が
  2 回符号を変える場合)、どの境界も gate していない contribution (`with_model` で登録した thruster が
  推進剤の floor で止まらない)
- **境界で角運動量を body に返す。** 探索が返す候補は $h = h_{max} + \delta h$ で、body 側は
  その $\delta h$ の交換をすでに積分し終えている。境界処理は $h$ を境界に載せ、$\delta h\,a$ を
  body に返す ($\omega \mathrel{+}= I^{-1} \delta h\, a$)。射影で上限に clamp する形では
  $\delta h$ が捨てられ、その分だけ全角運動量が減る
  ([#446](https://github.com/sksat/orts/issues/446) の症状 1) ので、角運動量の上限は
  `aux_bounds` に置かない
- **境界で変えた state は観測と終了判定に回す。** 境界処理が state を動かしたら、呼び出し側が
  最後に見た state はもう現在の state ではない。即時遷移が尽きるまで適用してから 1 度観測し、
  終了判定に渡してから再開する (遷移の途中の state は観測しない)。刻み始めるときの境界処理でも同じで、
  「呼び出し側は判定済み」と言われた state でも、動かしたなら判定をやり直す
- **境界で止まりながら刻むループは 1 つ。** `orts::boundary::walk_to_target` が「刻む → 境界で
  止まる → state を境界に載せる → モードを進める → 再開」を持ち、独立群・結合群・CLI の制御付き経路がそれを呼ぶ。
  境界の申告と処理を系が答える (`HasBoundaries`) ので、経路ごとに手順を書き直さない
- **時刻の許容は設定で決める。** 探索は交差を含む区間がこの幅に収まるまで半分にするので、報告する
  時刻が、見つけた符号変化からどれだけ離れうるかである。一定トルク $\tau$ で駆動されるホイールは
  上限を $\tau \cdot \varepsilon_t$ 超えたところで保持され、body はその分の交換を保つ。半分にする
  ごとに、狭めているステップの再計算が 1 回増える。既定は 1 ms。
  **縛るのは絞り込みの分だけである**: 符号変化は計算された軌道の上のものなので、宇宙機が実際に
  境界へ達する時刻との差には state の積分誤差も乗り、交差のところで判定値が平坦なら値の小さな
  誤差が時刻の大きな誤差になる (`RootOutcome::Roots` の `bracket` の doc と同じ)。
  **下限は f64 の時刻分解能である**: 探索は「半分割しても区間が f64 で変わらなくなった」時点でも
  止まるので、絶対時刻が大きいところでは許容ではなく分解能が答えを決める ($t = 10^{15}$ では
  0.25 秒の区間が 1 回で止まる。$10^{15} + 0.125$ が次の表現可能な時刻である)
- **契約が成立する範囲は、このループを通る経路である。** `Integrator::integrate` で系を直接
  刻む経路には root の探索がないので、モードは `Free` のまま動かず、上限も守られない
  (0.53 N·m·s のホイールを 0.1 N·m で 20 秒駆動すると 2.0 N·m·s に達する、実測)。上限を
  守るのは境界処理であり、それを走らせない経路では宣言しただけでは何も拘束しない。ホイールの
  角運動量を射影で上限へ戻す形は、body が積分し終えた交換を捨てて保存量を壊すので採らない

### 推進剤を 1 つのプールとして扱う

推進剤は宇宙機に 1 つのプールで、dry mass も 1 つである。独立タンク・二液式は適用範囲外とする。
従来は `ThrusterSpec` と `ThrusterAssemblyCore` の 2 箇所が dry mass を持ち、どちらも評価時に
`state.mass <= dry_mass` で出力をゼロにしていた (どちらも本 PR で削除した)。この比較を置き換える
理由は 2 つある。

- **床が 2 箇所にあると、消費者ごとに違う床を持てる。** 単一プールという物理と表現が合わない
- **RHS の中の比較は探索を壊す。** root の探索は同じ区間を幅を変えて再計算するので、ステージ間で
  「枯渇したか」が切り替わると到達時刻を誤って報告する (上の $0.2r$ と同じ機構)

代わりに、**プールを `StateEffector` として登録する**。

| プールが持つもの | 置き場所 |
|---|---|
| 床 (固定値) | effector 自身 |
| 枯渇モード (離散状態) | `AugmentedState::modes` の、この effector のブロック 1 つ |
| 連続質量 | `plant.mass` のまま (aux に複製しない。`state_dim() = 0`) |
| 到達境界 | `StateEffector::boundaries` の申告 1 つ (解除はない。枯渇は吸収状態である) |

こうすると、境界の申告・探索・処理は RW と同じ仕組みに乗り、系が持つ境界という別の種類を
足す必要がない。境界で質量を床に載せるのは `settle_boundary` で、返す量は `BoundaryExchange` に
質量の項を足して表す。

**消費者はモードで gate する。** thruster は `Model<SpacecraftState>` で、モデルの評価に modes は
渡らない。系が推進系専用の登録枠を持ち、プールのモードで評価を止める。`mass_rate < 0` やモデル名から
推進系を推測しない (drag や RW まで止めてしまう)。テレメトリの評価経路
(`model_breakdown` / `load_breakdown`) も同じ gate を通す。RHS だけ止めると、枯渇後も記録の上では
推力が出る。

**質量のない state は領域の外である。** 探索は交差前のモードで区間を刻み直すので床を越えて試行し、
十分広いステップは質量 0 以下のステージに達する。力を加速度に変えるものは全てそこで質量で割るので
(thruster、パネルの drag / SRP、並進力を返す effector)、`F/m` は無限大になる。試行した state は
捨てられるので伝播の結果は変わらない (RK4 / DP45 / DOP853 で交差の時刻 99.0005 s と終端の速度が
一致、実測) が、導関数は公開 API で telemetry の内訳も同じ値を通るので、有限を返すことを契約にする。

**その判定は系が 1 度行い、落とすのは加速度だけである**: 質量が正でない state では、model と
effector が返した加速度を 0 にする (model ごとに自衛させると、thruster が自衛してもパネルが無限大を
作る)。**質量流量は残す**。$\dot m = T/(I_{sp} g_0)$ は質量によらないうえ、ステップの終端を床の
向こうへ運ぶのはこの項だからである。潰すと、床をまたぐステップの両端が床より上に残り、交差が次の
ステップまで報告されない (実測: 推進剤 99 kg を 1 kg/s で燃やす 100 秒ステップは最終ステージが
質量 0 になる。流量まで潰すと終端質量が 16.67 kg になり、99 秒での交差が第 1 ステップでは
見つからない)。

この領域外の state を model / effector に渡すのは設計であり、`Model::eval` と
`StateEffector::derivatives` の rustdoc に書いた: 呼ばれた側は panic せず有限の値を返し、加速度は
系が落とす。

**初期質量は 3 通りに分ける**: 床未満は構築時に拒否する (settle で床まで増やすと、入力の誤りを
質量の追加で隠す)、床ちょうどは最初から枯渇モード (残余がちょうど 0 は「越えていない」ので、
刻み始めるときの境界処理では拾えない)、dry mass より上は推進剤あり。`dry_mass > 0` を必須にする理由は上の
「境界外の RHS」と同じで、特異点 `mass = 0` を境界 `mass = dry_mass` から離すためである。

**保存の扱いは RW と違う。** 排気は運動量を系の外へ運ぶので、質量の超過分を戻しても速度・姿勢は
厳密には復元されない。局所化の誤差として、余分な $\Delta v \approx (T/m_{dry})\,\delta t$ を
許容の予算として書く (時刻の許容が $\varepsilon_t$ なら $\delta t \le \varepsilon_t$)。

### 制御の 3 層

Basilisk や Orekit と同様の 3 層分離を採用する。

| 層 | 状態 | 用途 |
|---|---|---|
| ContinuousModel (`Model<S>`) | なし (純関数) | drag, SRP, 重力場 (zonal / 球面調和), gravity gradient, memoryless 制御則 |
| StateEffector | ODE 状態の一部 | RW 角運動量、ジンバル角 (力学バックリアクション) |
| DiscreteController | 内部状態 (`&mut self`) | PID, B-dot (有限差分), フィルタ, モード遷移 |

- **ContinuousModel の境界**: memoryless な計算のみ。サンプル信号、フィルタ、anti-windup、モードロジックは discrete 側に属する
- **DiscreteController**: 固定サンプル周期で segment-by-segment に積分する。制御区間内はコマンドを凍結し (ZOH)、adaptive solver の内部サブステップでも不変とする。共有可変状態 (`Arc<Mutex>`) は使わない

### 搭載機器の磁場を磁気センサに入れる

MTQ は姿勢を変えるための磁場を出し、同じ機体の磁気センサはその磁場も読む。
読み値は次の形で表す。

$$
B_\mathrm{meas} = \mathrm{noise}\left(R_{bi} B_\mathrm{earth} + K u\right)
$$

$u$ は MTQ assembly が command を物理化して clamp した rod ごとの dipole [A·m²]、$K$ は磁気センサごとの結合行列 (3×N) である。
$K$ の列 $i$ は rod $i$ の 1 A·m² が磁気センサの位置に作る磁場 [T] を body frame で表す。

- **結合は磁気センサが持つ**: $K$ は磁場源と受け手の組で決まる量で、位置のほかに配線や機体の磁性材の影響を含む。地上試験で測った $K$ をそのまま書けることを主経路にし、点 dipole の幾何から $K$ を作る constructor は補助とする。rod の長さと距離が同程度になる近距離では点 dipole 近似が崩れるため、幾何の側を主にすると実機の値を表せない
- **rod ごとの実現値は MTQ が決める**: command の物理化と clamp はトルクと同じ経路 (`MtqAssemblyCore`) で行い、トルクに効く dipole と磁気センサに入る dipole を同じ値にする
- **磁場源の状態は省略できない入力にする**: センサの評価は搭載磁場源の状態を必ず受け取り、磁場源の無い衛星は「無い」と明示して渡す。既定で干渉なしとする口を作ると、結合を設定した衛星で渡し忘れても干渉が黙って消える
- **トルクの環境磁場には足さない**: $K u$ は磁気センサの位置での局所場であり、MTQ が受ける $m \times B$ の $B$ は地磁気モデルのままにする。機体内部の磁場どうしの力は内力で、機体全体の角運動量を変えない
- **残留磁化は 2 つの量で表す**: 機体の残留磁化は、地磁気からトルク $m_\mathrm{res} \times B$ を受ける等価 dipole $m_\mathrm{res}$ と、磁気センサの位置に作る一定の磁場 $b_\mathrm{res}$ (較正で測る hard-iron offset) の 2 経路で効く。読み値は $\mathrm{noise}(R_{bi} B_\mathrm{earth} + K u + b_\mathrm{res})$ になる。2 つは独立に与える。残留磁化は機体に分布しているので、1 点の磁場は dipole moment からは決まらない。$m_\mathrm{res}$ から点 dipole の位置を仮定して $b_\mathrm{res}$ を導く口を作ると、決まっていない位置を API に固定することになる。$m_\mathrm{res}$ は外乱トルク (`[satellites.disturbances]`)、$b_\mathrm{res}$ は磁気センサの設定に置く。どちらも定数で、温度やヒステリシスによる変化は扱わない
- **MTQ の rod の moment は、遅れて追従する駆動と残留磁化から決める**: command を変えても rod の moment はすぐには変わらず、切った後も鉄心に磁化が残る。時分割の運用では MTQ を切ってから磁気センサを読むまで待つので、この 2 つが無いと、待ち時間と、待っても残る誤差を評価できない。rod ごとに次の 3 段で表す。(1) 駆動 $d$: コイルの電流を、それが作る moment で表した量。command を時刻 $t_k$ に採用したら、$d(t) = d(t_k^-)\,e^{-(t-t_k)/\tau} + c\,(1 - e^{-(t-t_k)/\tau})$ ($c$ は clamp 済みの command) と一次遅れで追従する。コイルの L/R、渦電流、駆動回路を区別せず、立ち上がりも立ち下がりも同じ $\tau$ とする。$\tau = 0$ では $c$ に段差で切り替わる。(2) 残留 $r$: 正規化した駆動 $v = d / m_{\max}$ を入力とする、幅の違う play operator の重み付き和 (Prandtl–Ishlinskii 型)。幅 $\rho_j \in (0, 1)$ の operator の状態は $z_j \leftarrow \mathrm{clamp}(z_j,\ v - \rho_j,\ v + \rho_j)$、残留はいま切ったら残る値 $r = \sum_j w_j\, \mathrm{clamp}(z_j, -\rho_j, \rho_j) / \rho_j$ とする。入力を command でなく遅れた駆動にするのは、短いパルスでは駆動が command まで届かず、鉄心は届いた駆動の分しか磁化されないからである。command で更新すると、短いパルスの繰り返しで残留だけが進む。(3) moment $u = d + r\,(1 - |d| / m_{\max})$: 最大で駆動しているときは $d$、切ったときは $r$ で、その間を線形につなぐ便宜的な合成である。駆動が $\pm 1$ の範囲にある限り operator の状態は $\pm(1 - \rho_j)$ を出ないので、残留が取りうる最大は $\sum_j w_j \min(1, (1 - \rho_j)/\rho_j)$ である。これを $m_{\max}$ 以下に制限するので、$|r| \le m_{\max}$、したがって $|u| \le m_{\max}$ になる。重みの和そのものではなく取りうる最大で制限するのは、駆動の終わり近くでだけ立ち上がる曲線には、重みが $m_{\max}$ を超える幅の広い operator が要るからである。区間の中で $d$ は単調に $c$ へ近づき、play operator は単調な入力に対しては最後の入力だけで状態が決まるので、区間の中の $r$ と $u$ は、区間の始まりの状態から時刻の純関数として決まる。そのため積分器の状態には足さず、adaptive な積分器が step を棄却して同じ時刻を評価し直しても、同じ moment になる。同じ command を後の tick でもう一度採用しても、指数関数はいまの値から始め直しても同じ曲線をたどり、残留もその曲線に沿って同じ状態になるので、command を保持する区間を何 tick に分けても結果は変わらない。rod の状態 (区間の始まりの駆動と残留の状態) は 1 つの値型 (`MtqMomentDrive`) が持ち、command を採用したときだけ、時刻の順に変わる。トルクはその区間の曲線を時刻で評価し、磁気センサは同じ時刻の $u$ を $K u$ で読む。tick では command を採用する前に読むので、磁気センサの読みは左極限になる。残留の operator は、消磁した rod を駆動 $v$ で切った後の残留 $R(v)$ の実測表から決める: 幅を等間隔に並べ、表を線形補間した曲線に重みを非負の最小二乗で合わせる。最大駆動の後の残留を外挿しないよう、表は $v = 1$ で終わることを求める。合わせた結果が表から大きく外れる表は受け付けない。データシートの residual moment $M_r$ しか無いときは、幅 1/2・重み $M_r$ の operator 1 個にする。値 1 つでは幅が決まらないので、これは仮定である。仮定として置いていること: 簡略化として、磁気センサの結合 $K$ は通電中と残留とで同じとする。通電中はコイル自身の磁場と作動点に依存する鉄心の磁化分布があり、切った後の残留の分布と同じとは限らないので、on と off を別々に較正して差が許容できないなら、通電分と残留分に別の $K$ が要る。温度依存は扱わない。固定刻みの積分器で刻みが $\tau$ に比べて長いと、磁気センサの読みは正しくても過渡のトルクの積分が粗くなるので、その組み合わせは警告する。時分割の待ち時間は controller の tick の刻みでしか表せない
- **rod ごとに応答と残留を設定できる**: 実機の rod は軸ごとに時定数や残留が違う。時定数と残留 (値 1 つか曲線) は magnetorquer 全体の既定値として書け、rod ごとの表 (`rods`、x・y・z の順の 3 要素) で上書きできる。rod の表に書かなかった時定数は既定値を引き継ぐ。残留は、rod の表に値も曲線も無ければ既定値を引き継ぎ、どちらかがあればその rod の定義で置き換える (同じ表に両方は書けない)。値か配列かを key ごとに許す形 (スカラーまたは長さ 3 の配列) は、型・エラー・将来の rod ごとの量が増えたときの扱いが複雑になるので採らない。固定刻みの積分器の警告は、rod の時定数のうち最も短い正の値で判定する
- **command を 0 にした後の残留は、時間とともに減る (磁気余効)**: 鉄心の残留は、駆動を切った後も熱活性化でゆっくり (秒から時間の単位で、時間の対数に比例して) 減る。rod ごとに、clamp 後の command が厳密に 0 になった時刻からの経過時間 $\Delta t$ で、残留に $q(\Delta t) = q_\infty + \sum_j a_j e^{-\Delta t/T_j}$ を掛ける ($a_j \ge 0$、$q_\infty = 1 - \sum_j a_j \ge 0$ なので $q(0) = 1$)。時間の対数に比例する減り方 (Street–Woolley の $S \ln(1 + t/t_0)$) をそのまま使わないのは、長い時間で負になり、残留の符号が反転してしまうからである。$T_j$ を等比に並べた指数の和は、測った時間の範囲で対数の減り方をよく近似し、長い時間では $q_\infty$ に落ち着く。同じ 0 の command を後の tick でもう一度採用しても時計は進み続ける。次に非 0 の command を採用するときは、それまでの $q$ を play operator の状態に掛けてから時計を止める ($z_j \leftarrow q\, z_j$)。掛けずに出力にだけ $q$ を掛けると、長く切った後に play を動かさない程度の小さな駆動を入れた瞬間に、残留が元の値に跳ね戻る。駆動が 0 に落ち着いた後は各 operator の状態が幅の内側にあるので、状態に掛けても出力はちょうど $q$ 倍になり、残留は連続につながる。駆動がまだ 0 に落ち着く前 (時定数 $\tau$ が余効より長い場合) に再び駆動すると、状態の一部が幅の外にあるので連続にはならない。これは近似で、余効は play operator の状態を一様に縮めるものとして扱い、符号・振幅・履歴による違いは扱わない。パラメータは、command を 0 にした後の残留の比 $R(t)/R(0)$ の実測表から決める: $T_j$ を表の最初の時刻の 1/10 から最後の時刻の 3 倍まで、10 倍あたり 3 個の等比に置き (最初の時刻ですでに大きく減っている表には、それより速い項が要る)、$1 - q(t) = \sum_j a_j (1 - e^{-t/T_j})$ を非負の最小二乗で合わせる。合わせた $\sum_j a_j$ が 1 を超える (残留が負になる) 表と、表から大きく外れる表は受け付けない。表の最後の時刻より長い時間の減り方はデータで決まっていないので、長い時間の $q_\infty$ は表の範囲から外挿した値になる。rod ごとの表 (`rods`) でも上書きでき、書かなかった rod は magnetorquer 全体の値を引き継ぐ。残留の無い rod に書いた表と、どの rod にも残留が無いときの全体の表は、減らすものが無いので受け付けない (書く場所を間違えても黙って無視されないように)。時計は command を 0 にした時刻から進むが、駆動が落ちきるには時定数 $\tau$ の 5 倍ほどかかり、その間も残留は駆動で動いている。駆動が落ちきる前に再び駆動したときの残留の跳びも、その間の余効の分だけ生じる。どちらも余効の最も短い $T_j$ が $\tau$ より十分長ければ小さいので、$T_j < 10\tau$ の項を持つ rod は警告する
- **地磁気モデルは 1 か所で選ぶ**: MTQ のトルク、残留 dipole のトルク、磁気センサは同じ地磁気モデル (`orts::magnetic::igrf_field_for_body`、地球は IGRF、他天体は場なし) を使う。別々に選ぶと、MTQ と磁気センサが別の場を見て制御則の検証が成り立たなくなる。WASM host の `magnetic-field-eci` は従来どおり TiltedDipole を返す
- **tick 境界の左右**: 磁気センサは tick 境界の左極限、つまり直前の区間で ON だった command の磁場を読み、その tick で返った command は境界の右側から効く。plugin が同じ tick の中で MTQ を止めてから読むことはできないので、読む前に止める運用 (duty cycling) は 1 tick 前の command で表す。テレメトリが tick と同じ時刻に磁気センサを評価し直すときも左極限の command を使い、controller が受け取った読み値と一致させる

## プラグインアーキテクチャ

宇宙機の制御則やミッションロジックを、host (orts) から分離した外部プラグインとして差し替え可能にする。
再コンパイルなしに制御則を試行錯誤できるようにすることが目的。

### 設計方針

- **guest はサンプル tick でのみ呼ぶ**: guest を ODE RHS のホットパスから完全に外し、tick (segment 境界) でのみ呼び出す。返った command は actuator に ZOH でセットし、次の区間を native Rust で積分する。射程は制御側のみで、ODE RHS で評価される環境モデルのプラグイン化は対象外
- **戻り値は物理量ではなく論理指令**: guest は ExternalLoads (物理量) ではなく per-device のアクチュエータコマンド (MTQ 磁気モーメント、RW 速度/トルク、スラスタ throttle) を返す。物理化 (トルク・力への変換) と 2 段階 clamp (ドライバ受付範囲 / 物理制約) は Rust 側の actuator assembly が担う。plugin が actuator allocation まで担当することで、実機の flight software に近い制御を書ける
- **環境情報は tick 開始時の snapshot を一括渡し**: host が tick 開始時に TickInput (真値 state、デバイスごとのセンサ読み値、actuator テレメトリ、epoch) を確定して渡す。磁場のような一部の値は host-env import による on-demand 取得も残す。WASM 境界の marshalling は WIT の Canonical ABI に任せる (独自シリアライズ (postcard) 案は、WIT が型と互換性を管理できるため棄却)
- **既存 Rust 実装は削除せず oracle に使う**: 同じロジックの Rust 実装とプラグインで同等性を検証する。精度契約は 2 種類を区別する: native Rust ↔ WASM は tolerance ベース (現行 1e-4)、sync backend ↔ async backend は bit-exact。backend 追加時は同等性テストを pass しないとマージしない (CI enforce)
- **ミッションモードマシンは 1 プラグイン内部で分岐**: モード切替 (Detumble → Nadir → Burn) は host が guest を差し替えるのではなく、guest 内部で分岐する。guest は current-mode で現在モードを公開する (現状は run が Store を占有するため並行取得に制約がある)

### WASM backend

インターフェース契約は Component Model + WIT に置く (`orts/wit/`)。
record / variant などの高級型を宣言的に記述でき、wit-bindgen が多言語の guest bindings を生成する。
orts の長期的な API 契約として安定化させる対象はこの WIT であり、破壊的変更は version directory (`v0`, ...) で互換性を管理する。

ランタイムは wasmtime + Pulley interpreter を採用する。

- Pulley は pure Rust の portable interpreter で、JIT 最適化の非決定性が実行層に入らない。決定論を config 調整なしで担保できる
- Component Model と wit-bindgen を first-class で使える (wasmi を採用しなかったのは Component Model 非対応のため)
- 配布は portable な `.wasm` (実行時に Cranelift で compile)。事前コンパイル済み `.cwasm` の配布は [ROADMAP.md](ROADMAP.md)

### WebSocket の client から controller を受け取る

`orts serve` は接続を認証しないので、WebSocket の client が送ったパスを server のファイルとして開かない。
`[gravity_field]` と `space_weather` のパスと同じ扱いで、controller の `.wasm` も client がパスで名指しすると拒否する。
client は component の中身を送り、config はその SHA-256 で component を指す (`controller = { type = "wasm", sha256 = "…" }`)。
command line で渡す config file の `path` は、server を起動した人が書くのでこれまでどおり受け付ける。
逆に config file の `sha256` は拒否する。file には component を送った接続が無く、参照を解決できないからである。
upload は client の code を server で走らせるので、server を `--allow-controller-upload` で起動したときだけ受け付ける。
flag が無ければ binary message も `sha256` の controller も、flag を名指しする error で拒否する。

- **送り方**: `/ws` の binary message 1 つが component 1 つ。server は `controller_uploaded` で SHA-256 を返す。JSON に base64 で入れる案は、中身が 4/3 に膨らみ、text message は未読 key の警告のために 2 回 parse されるので採らない。binary の前に宣言の message を置く案は、宣言だけ通って中身が拒否された場合の対応づけを server が状態として持つことになるので採らない
- **参照**: config に中身を直接書く案は、同じ controller の衛星を並べた fleet が同じ bytes を衛星の数だけ送ることになるので採らない。SHA-256 は client が自分で計算できるので、upload の応答を待たずに次の message を送れる (1 つの接続の message は順に処理される)。compile cache の key にもなる。cache が key を bytes から計算するので、別の bytes が同じ key で cache を引くことはない
- **保持**: component は送った接続が持ち、切断で捨てる。他の接続が送った component は指せない。1 接続 4 個まで、1 個 8 MiB まで、server の全接続の合計で 128 MiB まで。接続の数には上限が無いので、1 接続の上限だけでは server の memory を抑えられない。満杯なら新しい component を拒否する。古いものを追い出すと、受理を伝えた component が使う前に消えるので追い出さない。衛星を作った component は、その衛星が持ち続け、合計には数えない。持ち続けるには衛星を足す必要があり、fleet の他の部分と同じ増え方になる
- **受理の意味**: upload で確かめるのは大きさと component の先頭 8 byte だけで、compile は衛星を作るときに行う。compile は sync / async の backend ごとに engine が別なので、upload の時点では backend が決まっていない
- **sandbox**: WASI の filesystem、環境変数、network は guest に渡さない。CPU 時間と memory は次節の上限で抑える

### guest の実行の上限

guest は host が書いていない code で、upload を許した `orts serve` では host が選んでもいない。
そのため、どこから来た bytes か (config file の `path`、upload) によらず、すべての WASM controller を同じ上限で走らせる (`orts::plugin::wasm::GuestLimits`)。
config file の guest も、bug で返らなければ `orts run` を止め、`orts serve` の manager を止める。

- **turn の期限 (wall clock)**: guest が制御を持っている区間を turn と呼ぶ。host が制御を渡したとき (instantiate、`metadata` の呼び出し、`run` の開始、`wait-tick` が tick を返したとき) に始まり、guest が `wait-tick` を呼ぶか呼び出しから返ると終わる。1 turn が 5 s を超えると trap にする。`wait-tick` の中で次の tick を待つ時間は turn に数えない。engine の epoch を 10 ms ごとに進める thread を engine ごとに置き、store の epoch deadline callback が turn の経過時間を見る。async backend の store は epoch ごとに runtime へ yield するので、長い turn が worker thread を占有しない
- **fuel を採らない理由**: fuel は同じ入力なら同じ命令で止まる (決定論) が、要件は manager を止める wall clock の上限で、epoch の方が instrumentation が軽い。tick ごとの fuel の補充には host import から `Store` に触る仕組み (call hook など) も要る
- **host の中で止まる guest**: host の関数の中で止まった guest は wasm を走らせていないので、epoch が届かない。sync backend では、その待ちが host の中断も回収もできない OS thread を 1 本持ち続ける。guest の WASI context (preopen 無し、stdin は閉じ、socket の address はすべて拒否) で guest が待てるものとして見つけたのは clock の待ち (`std::thread::sleep` は monotonic clock の subscription を poll する) なので、linker の monotonic clock を差し替え、subscription がすぐ ready になるようにした。controller は simulation の時刻で動き、wall clock で待つものが無い。`now` と `resolution` はこれまでどおり clock を読む。ほかの host の関数が止まった場合に備え、controller は guest を turn の期限 + 1 s までしか待たず、過ぎたら止まった guest として error を返す。そのとき sync backend は worker thread を手放し、async backend は task を abort する
- **`run` の前の `wait-tick`**: `run` の前 (`metadata` の中など) に来る tick は無い。待たずに `None` を返し、呼び出しを error にする
- **memory**: linear memory 1 つあたり 256 MiB、table 1 つあたり 65,536 要素、store あたり instance 32・memory 4・table 16・component resource (WASI の stream や pollable) 1024 まで。超える grow は上限を名指しする error の trap になる。wasmtime の既定の個数上限 (各 10,000) のままだと、1 つあたりの上限が個数倍に膨らむ。example の guest で測った最大は memory 1,179,648 bytes (C の `nos3-adcs`)、table 109 要素
- **msg-io**: `send-message` は message を host の memory に copy するので、linear memory の上限では抑えられない。1 turn に 4096 件・4 MiB まで。controller が caller に渡す前に溜める量はその 2 倍まで (最初の tick の応答は、`run` の開始から最初の tick までの turn と最初の tick の turn の 2 つ分を運ぶ)。超えたら tick を error にする。instantiate と `metadata` の中で送った message は捨てる。最初の tick より前に受け取る者は無く、SDK の guest は `metadata` と `run` の両方で `init` を呼ぶので、残すと 2 回届く。`orts serve` は msg-io を配送しないので、tick ごとに message を捨てる
- **log**: `host-env.log` は 1 turn に 64 record まで、1 record は 4 KiB まで。超えた record は捨て、捨てたことを 1 度だけ warning で書く。host の log (とその先の disk) を guest が埋められないようにする
- **決定論との関係**: 上限の内側で終わる実行は、上限を入れる前と同じ出力になり、sync と async の backend は bit-exact のままである。期限は wall clock なので、期限に近い guest が止まるかどうかは machine の負荷に依存しうる。期限で止まった実行は不完全な実行であって、別の結果ではない

### 決定論性の運用ルール

- guest / host 両方で libm crate を強制する (sin/cos 等の host libm 実装差で oracle が破綻するため)
- guest 側は HashMap 禁止、BTreeMap のみ (iteration 順序の決定論)
- wasmtime / wit-bindgen は minor 固定で pin し、更新時に oracle 回帰テストを回す
- host 側で `Command::is_finite()` を毎 tick チェックし、guest の NaN 出力を弾く
- guest の実行の上限 (turn の期限) は wall clock で測るので、止まるかどうかは決定論の対象外。上限の内側で終わる実行の出力は変わらない (「guest の実行の上限」参照)

### sync / async デュアルバックエンド

WASM guest を駆動するホスト実装は sync (OS thread + channel) と async (tokio task + fiber) の 2 つが並存する。
どちらも同じ trait (PluginController) を実装するので、呼び出し側からは透過。
per-tick コストは同等で、async の優位は per-satellite メモリにある (OS thread の MB 級 stack に対し task は KB 級)。

- **決定論契約**: 順次呼び出し + single worker で sync / async は bit-for-bit 同じ結果を出す (oracle で常時検証)。multi-worker の throughput mode は決定論契約の外にある別モード
- **選択**: CLI の `--plugin-backend sync|async|auto`。auto は衛星数の閾値で切り替える
- **呼び出しコンテキスト制約**: async backend の update は内部で `Handle::block_on` を使うため、tokio async タスクの中から直接呼ぶと panic する。平の同期コードか `spawn_blocking` から呼ぶこと (`orts serve` の sim loop は `spawn_blocking` に退避済み)

なお、plugin 層の PluginController と既存の DiscreteController は意図的に並存している (plugin 側は Command 型と TickInput を固定し、WASM guest と native 実装で同じ形を共有するため)。
trait の統一は [ROADMAP.md](ROADMAP.md)。

### ノード間メッセージング (msg-io)

地上局 ↔ FSW と将来の衛星間通信のメッセージを運ぶ transport 層。
制御ループ (tick-io) とは独立させる。

通信は常に component ↔ component と考え、FSW が見る口 (port kind) と、その口が何に配線されているか (connection) を分ける。

- **port kind**: tick-io (制御出力の control plane) / msg-io (node ↔ node の datagram service) / stream-io (順序バイトの conduit)
- **connection の属性**: scope (intra-node / inter-node)、impairment (lossless / impaired)、time model (deterministic-tick / replay / live)。これは config 軸を増やす話ではなく思考の枠

transport は dumb pipe とし、配送とアドレッシングのみを担う (payload は解釈しない)。
fire-and-forget や request-response といった interaction model はアプリ層 (payload + SDK ヘルパ) に置く。
こうすると同じ WIT 契約の上に複数モデルを載せられ、モデルを差し替えても契約は変わらない。

データモデルは論理型 kind (content-type、名前空間 + version 規約) と payload のエンコーディング (key-value / binary / json) を分離する。
envelope は最小限に保ち、host 採番メタ (seq、配送 tick 等) はそれを読む consumer が現れるまで足さない (YAGNI)。

配送意味論:

- **受信**: host が tick 境界で inbox を凍結し、guest が recv-batch で drain する。tick 途中の新着は次 tick へ回るので、いつ何回呼んでも観測は不変 (決定論)
- **送信**: append。src は host が注入する (なりすまし防止)

非決定論の発生源は対話入力 (WebSocket) のみ。
host が tick 境界で gate して「どの tick で何を配ったか」を確定すれば、config の `[[command]]` と同形のコマンドタイムラインになり、それを流し直せば全体が bit-for-bit 再現する。
録った運用セッションがそのまま oracle / 回帰テストになる。

### バイトストリーム接続 (stream-io)

実機通信は「上位 = パケット / 下位 = バイトストリーム」のことが多く、ArkEdge では各コンポーネントを [`arkedge/kble`](https://github.com/arkedge/kble) (virtual harness) で配線している。
orts をその harness に組み込むための named byte stream の口が stream-io。
純 sim では msg-io を、実機ツール統合では stream-io を使い分ける。

- **dumb byte conduit**: orts は中身を解釈しない。framing (EB90 / C2A / CCSDS 等) やプロトコル解釈は FSW 側 + kble pipeline の責務。射程はバイトストリーム層まで (RF/PHY は対象外)
- **決定論**: host が tick 境界で受信バッファを凍結し送信を flush する。足りないフレームは次 tick へ持ち越して FSW が再組立する
- **no-data と closed の区別**: 空 `list<u8>` では「今 tick データ無し」と「相手切断」を判別できないため、result 型で区別する
- **no-drop 契約**: bounded queue が溢れたら byte を drop せず overrun とし、host が authoritative に sim を停止する (drop はフレーム破壊を隠すため)
- **named streams**: guest は自分の local 名 (`"comlink"` 等) だけを見る。host が外部への対応づけを持ち、guest から他衛星の stream は見えない
- **live ブリッジ**: stream ごとに素の binary WebSocket endpoint を公開する (kble 専用プロトコルにしない。binary WS を喋るものなら何でも繋がる)。WS 切断は transient、同一 stream への新接続は後勝ち。stdio ブリッジは専有ケーブルで、config reload は透過再 attach (FSW から見て連続リンク。WS の「再接続 = 新ストリーム」と意図的に非対称)
- 将来の RF はこの byte seam の外に別 sideband (modem のデバイス模型化) で扱う。`stream-read` を variant にしてあるのは gap/erasure イベントを足す余地のため

## ミッション規模と力学モデル

常にフルスペックの計算をするのは過剰なので、系や計算ロジックや精度は切り替え可能な設計とし、一つのモデルで全てをカバーしない。
例えば SSO の計算にはせいぜい地球 - 月 - 太陽の系があればよく、大気抵抗も詳細モデルと抵抗係数のみの簡易モデルを選べるようにする。

| ミッション | 中心天体 | 必要な天体 | 主な摂動 |
|---|---|---|---|
| LEO (ISS 等) | 地球 (固定) | 月・太陽 | J2+ (数 m 級 OD では球面調和 ≥70×70), 大気抵抗, SRP |
| GEO/SSO | 地球 (固定) | 月・太陽 | J2, SRP, 第三体 |
| 月探査 | 地球↔月 | 地球・月・太陽 | 月 J2, 3 体力学 |
| 小惑星探査 | 太陽↔小天体 | 太陽・惑星群 | SRP |
| 外惑星探査 | 太陽↔各惑星 | 太陽・全惑星 | スイングバイ |
| 太陽系シミュレーション | なし (SSB) | 全天体 | 相互重力 |

モデルの適用範囲を逸脱した場合はシステムが検知して積分を停止する。
現在検知するのは数値発散 (NaN/Inf) と大気圏突入 / 衝突。
未考慮天体の摂動監視と SOI (影響圏) 逸脱の検知は未実装 ([ROADMAP.md](ROADMAP.md) の惑星間遷移)。

中心天体の切り替えが必要な惑星間ミッションへの対応は段階的に進める ([ROADMAP.md](ROADMAP.md) 参照)。
切り替えを実装する際の設計制約:

- 第三体重力は差分形式 `a(sc) - a(primary)` で計算し、フレーム切替を純粋な座標変換にする
- 切替時は積分器をリスタートする (FSAL 破棄、刻み幅リセット)
- 地球-月系はネストした SOI が必要 (月は地球 SOI 内)
- ラグランジュ点付近では SOI が破綻するため、摂動強度比ベースの監視で対応する

## 設計規約

- **四元数規約**: Hamilton 規約、スカラー先頭 `(w, x, y, z)`。右手系
- **単位系**: km, km/s, kg (軌道力学の慣例)。SI (m) への変換は明示的に行う
- **座標系の型付け**: フィールド名と型で座標系を明示する。`ExternalLoads<S::Frame>` の acceleration は慣性系 [km/s²]、torque は機体座標系 [N·m]。座標変換はモデル実装の内部で行う
- **ExternalLoads の不変条件**: acceleration / torque / mass_rate は加算的に合成する。全モデルは同一の immutable state snapshot に対して評価され、評価順序に依存しない
- **Model の純関数性**: `eval(&self, ...)` は副作用を持たない。内部状態が必要な計算は、力学バックリアクションを持つ連続状態なら StateEffector に、フィルタやモード遷移などの離散状態なら DiscreteController に置く
- **モデル登録の責務**: 環境モデルの登録は `orts::setup` に集約する。CLI (`orts run` / `orts serve`) は `SatelliteParams` を組み立てて渡すだけにする。エントリポイントごとに登録すると、二つが食い違ったときにどちらが正しいのか判断できない。actuator (RW, MTQ, thruster) は機体のハードウェア記述で決まるので、登録は呼び出し側に残す
- **外乱トルクの選択**: どの外乱トルクを解くかは config (`[satellites.disturbances]`) で選ぶ。姿勢を持たない衛星にトルクは install しないので、`[satellites.attitude]` 不在での指定は reject する。姿勢の状態と機体特性を述べる table とは別に置くのは、どの環境モデルを解くかが別の関心事だから
- **パネル形状は SRP と大気抵抗で共有する**: 機体の外形は一つなので、`[[satellites.panels]]` に書いたパネルは両方のモデルが使う。片方だけをパネルで表して他方を等方面で表す口は作らない。等方面のパラメータ (`srp_area_to_mass`, `ballistic_coeff`) との同時指定は、同じ力を二通りに述べていてどちらを使うか読めないので reject する
- **パネルの輪郭は optional**: パネルは面積と法線と圧力中心で表し、面内の輪郭は持たなくてよい。力の法則が輪郭を使わないからである。輪郭を書いたパネル同士だけが遮蔽の判定対象になる
- **遮蔽は日向の面積と重心で表す**: パネルごとに日向の面積比とその重心を求め、力は面積比でスケールし、トルクは日向の重心まわりに取る。全部日向か全部影かの 2 値では、一部だけ影に入るパネルが面全体ぶんの力を面の中心に出し続けて偽のトルクになる。影は和集合として扱うので、2 枚の和で覆われる配置も扱える。`cp_offset` は全面照射のときの圧力中心として残り、日向が偏ればそこから動く
- **太陽を遮る天体は一覧で持つ**: 遮蔽体は中心天体 1 つではなく `Vec<OccultingBody>`。月周回の衛星は地球の影にも入る (2026 年で年 4.0〜7.7 時間、月食の日)。遮蔽の幾何は天体ごとに持つ。円柱近似は周回している天体では食の長さの 0.5% だが、月周回から見た地球では 1.86 倍になる。合成は視円板の位置関係で 3 通りに分ける。離れていれば割合を足す(厳密)。一方が他方の内側にあれば大きい方を採る(厳密、手前の天体が奥の天体ごと隠している)。どちらでもない重なりでは `a + b - ab` を採る。厳密な答えは 2 円の和集合を第 3 の円で切った面積で、これは計算していない。この値は大きい方と和の間に入り、部分食 2 つから皆既を作らない(0.6 と 0.6 を足すと皆既になるが、実際にはどちらも部分食で和も皆既ではない)。3 番目の場合は既定の一覧でも起きる。月食の間は太陽が地球の後ろにあるので、衛星が月の terminator を通るとき地球の小さい視円板が月の輪郭をまたぐ。この幾何の規則は 2 天体まで、つまり library が作る一覧の範囲である。3 天体以上では、視円板が触れ合う天体を群にまとめ、群の間は足し (離れた部分を隠しているので厳密)、群の中は対称な `1 - Π(1 - aᵢ)` で合わせる。群分けは対称な関係なので並び順に依存しない。群の中を逐次に畳むと依存した (等半径の 0.8 / 0.5 / 0.4 が 0.98 と 1.1 になり、後者は皆既でないのに皆既になる)。対称な積は並び順に依存せず、1 天体が皆既でなければ皆既にならない。群の中は近似である。3 円が互いに触れる配置は対ごとの帳簿では解けない。中心天体の既定の幾何は consumer が決める。SRP 2 つは円柱、sun sensor は円錐で、これを揃えると固定済みの数値が動くため
- **モデルごとのテレメトリはモデル名で列を分ける**: 外乱トルクは、モデル名を含む component 名で 1 モデル 1 列として記録する。既知モデルごとに component 型を用意する案は、外部の `Model` 実装がテレメトリに出られなくなる。名前が実行時に決まっても `.rrd` は schema を持つので往復する。列名に使える文字は `[A-Za-z0-9_.]` に限る (`[`, `]`, `*` は entity path を往復しないことを実測した)。同名のモデルは `.2` で分ける (`#` は往復しないので使えない)。1 つの列に 2 値を書くと同一時刻の 2 サンプル扱いになり、行が増える
- **テレメトリはサンプル時刻で評価し直す**: 積分器が計算した値を流用しない。RK の内部段は観測点ではなく、適応刻みは棄却したステップも評価し、segment を読むモデルは境界で意図的に別の値を返す。コストは 1 サンプルあたり導関数 1 回ぶん (パネル 22 枚で 50 µs、実測)
- **センサの noise は seed と時刻で決める**: noise model は、同じ seed と同じ sim 時刻 $t$ に対して、呼んだ回数・順序・間隔に依らず同じ値を返す。内部の乱数列を 1 つずつ進める作りでは、値が「何回目に読んだか」で決まり、ある時刻の読み値を後から評価し直すと別の値になって、以降の読み値まで変わる。ホワイトノイズは (model, seed, $t$ の bit 列, 軸) を鍵にして SplitMix64 で一様乱数を作り、Box–Muller で正規乱数にする。乱数生成は自前で持ち、rand の version 更新で列が変わらないようにする (`ln` と `cos` は std を使うので、プラットフォームをまたいだ bit 単位の一致までは保証しない)。鍵に epoch を使わないのは、epoch を持たない run でも全サンプルに同じ noise が乗らないようにするため。bias random walk は独自の格子 $t_k = k \cdot dt$ の上の区分定数で、格子点の値を Lévy の中点構成 (区間 $[0, 2^{48}]$ の端から二分の Brownian bridge を下る) で鍵から直接引く。増分を 1 から $k$ まで足す作りは、読むたびに $k$ に比例する計算がかかり、遠い時刻を読むと止まる。中点構成は 48 段で、どの時刻でも計算量が同じで、値は格子点上の Wiener 過程そのものになる。格子点の間の線形補間は Wiener 過程にならないので採らない
- **センサの読み値も出力サンプル時刻で評価し直す**: noise が seed と時刻で決まるので、出力サンプル時刻にセンサを評価し直した値は、tick と重なる時刻では controller が受け取った値と一致する。tick と重ならない時刻の値は、controller が見ていない仮想的な読み値である。読み値の横に、同じ時刻の地磁気の真値 (body frame) も記録するので、差を取ればセンサが足したもの (noise、搭載機器の磁場) がわかる。controller の無い姿勢伝播の run でも、磁気センサの読み値を記録する。読み値は記録にだけ使うので、姿勢の伝播には影響しない。地磁気の真値は環境の値なので、磁気センサが無くても、姿勢を持つ衛星なら地磁気モデルのある天体で記録する
- **重力場モデルは排他**: `ZonalGravity` (J2/J3/J4) と `SphericalHarmonicGravity` (ICGEM gfc の完全球面調和) はどちらも J2 を含むので、同じ system に両方は登録しない。球面調和場を使うときは中心項 `PointMass` の μ に係数ファイルの GM (`SphericalHarmonicCoefficients::gm()`) を使う (`setup::CentralGravity::Harmonic(field)` は GM を場から取るので、builder の呼び手が二つの GM を書く余地はない): WGS-84 の μ (398600.4418) と EGM2008 の GM (398600.4415) の差は 7.5e-10 で LEO の along-track に ~0.3 m/日効く程度だが、中心項と調和項は一つのモデルなので二つの GM を混ぜない。場の評価 (tobari) は静的係数のみで、時変項 (`gfct` 等) は読み込みを拒否し、tide system は記録するだけで変換しない。絶対 epoch が無い system では経度依存項の地球回転角が定義できないので、J2000 への silent fallback ではなく panic にする
- **伝播 frame の選択**: 伝播する慣性系は型 (`OrbitalSystem<F>`) だが CLI の指定は値なので、`orts run` は `--frame` / `frame` を一度だけ解決して generic な本体に dispatch する。対応するのは軌道のみの伝播で、`gcrs` は Earth 専用・EOP 必須 (`--eop auto|PATH|zero`) とし、姿勢付き・コントローラ付き・`orts serve` では reject する (姿勢と plugin controller ABI が `SimpleEci` 固定なので、黙って `SimpleEci` に落とすと利用者の指定と実際の力学が食い違う)。どの frame で伝播したかは recording の metadata (`# frame = ...`) に残す
- **trait object ポリシー**: モデルや環境 trait (`GravityField`, `AtmosphereModel` 等) は `Box<dyn Trait>` で実行時差し替え可能とする。性能クリティカルなパスでは generic パラメータの monomorphization を使う
- **feature gate**: ネットワークからの取得 (CelesTrak CSSI、JPL Horizons) と plugin-wasm は feature flag で分離する。NRLMSISE-00、Rerun、WebSocket は常に build に入る。Rerun を分離するかは、`.rrd` を native format として使い続けるか (#311) と合わせて決める

## Viewer データフローアーキテクチャ

viewer への入力 (WebSocket ストリーム、CSV / RRD ファイル) は、すべて **Source** という単一の抽象として扱い、同じパイプラインに流す。
入力源ごとのモード切替を持たないのは、入力の差を adapter 層で吸収しておけば、複数 source の同時接続・比較表示 (将来) に自然に拡張できるためである。
データフローの図と経路は [ARCHITECTURE.md](ARCHITECTURE.md) を参照。

### 設計原則

- **DuckDB-WASM はローカルキャッシュ**: サーバーへのクエリを減らすための履歴ストア。リアルタイム表示のクリティカルパスには置かない
- **live 表示は JS バッファが正**: 3D (TrailBuffer) はストリーミングデータを直接表示し、DuckDB を経由しない。チャートは単一衛星の live 表示なら ChartBuffer を直接読み、複数衛星では live 中も DuckDB から読む
- **ファイル source は全体を持つ**: ファイルは有限で、読み込みを終えれば中身が決まる。そこでファイルを読み込むときは、TrailBuffer を切り詰めず、DuckDB も compaction しない。再生の範囲・3D の位置・点数・チャートは、どれもファイル全体を対象にする。TrailBuffer の上限 (75,000 点を超えると 50,000 点に切り詰める)、ChartBuffer の上限 (50,000 点) と DuckDB の compaction は、終わりの無いストリーム (WebSocket) で、メモリと描画の量を抑えるためにある
- **derived 値の計算元**: WebSocket source では、altitude, energy 等のチャート用 derived 値をサーバーが計算して state メッセージに載せる。`.rrd` の file source は、位置と速度から Kepler 要素と derived 値を arika-wasm で求める (CLI が CSV に書くのと同じ `KeplerianElements::from_state_vector`)。CSV の file source は、Kepler 要素はファイルの列から読み、derived 値だけを同じ関数で求める。どの source も与えなかった値は 0 ではなく NaN にし、チャートでは線を途切れさせる。DuckDB から読むチャートは、altitude, energy 等を SQL の derived 列で求める

### チャートデータソースの切り替えポリシー

| 状態 | データソース |
|---|---|
| live (単一衛星) | ChartBuffer (JS)。zoom した範囲の一部でも ChartBuffer に無ければ、zoom の詳細 |
| live (複数衛星) | DuckDB |
| zoom の詳細 | DuckDB (downsampled query)。query が失敗したらサーバーの query_range。複数衛星では結果が空のときも query_range |
| paused / seek | DuckDB。単一衛星では現在時刻までで切る。zoom したときは live と同じで、現在時刻では切らない。結果が届くまでは ChartBuffer (単一衛星) |
| ファイル source | 読み込みの途中は live と同じ。読み込み後は paused と同じ |

zoom した範囲は、チャートをダブルクリックするか、時間範囲のボタン (選択中のものを含む) を押すか、一時停止から live に戻るまで保つ。範囲は、表示する横軸の範囲として `TimeSeriesChart` の `xRange` に渡す。データを範囲で切って横軸をデータに合わせさせると、データソースが替わるたびに最初と最後の点の時刻が変わり、横軸が動くためである。

zoom 中は、範囲の全体が ChartBuffer にあれば ChartBuffer から、無ければ、範囲とその両隣の点を DuckDB に問い合わせた結果から描く。その結果が届くまでは、手元にあるデータのうち、範囲内に引ける線の期間が最も長いものを描く (`viewer/src/utils/zoomData.ts`)。両隣の点を加えるのは、範囲の端まで線を引くためで、縦軸の範囲にも、横軸の両端での線の値を含める。範囲の終わりより後の点が結果に無いとき (複数衛星では、無い衛星が 1 つでもあるとき) は、範囲内の最新の行がまだ DuckDB に入っていなかったかもしれないので、DuckDB の行が増えたときと、ChartBuffer が範囲の一部を捨てたときに問い合わせ直す。どの衛星にも範囲より後の点がある結果は、範囲内の行が揃っているので、そのまま使い続ける。DuckDB は古い行を間引くので、後で問い合わせ直すと粗くなることがある。複数衛星で範囲に点が無い結果は、サーバーに求めた詳細が後から DuckDB に入るので、使い続けずに問い合わせ直す。現在時刻で切らないのは、拡大した範囲より前へ seek しても、見ている範囲を空にしないためである。

zoom していないとき、live 中は ChartBuffer を読み、live でなければ DuckDB を読む。ただし、表示範囲で切った点の期間が DuckDB の結果より ChartBuffer の方が長いあいだは、ChartBuffer から描く。seek の前の範囲の結果が残っているときや、DuckDB への取り込みが途中のときがこれに当たる。間引いた結果の最後の点が現在時刻より大きく手前になるとき (長いファイルの全体を表示して先頭近くへ seek したとき) も、間引いていない点を持つ ChartBuffer から描く。点は手元にあるので、一時停止や読み込みの直後にチャートを空にしないためである。ChartBuffer は古い点を捨てるので、この間に描けるのは範囲の一部だけのことがある (`viewer/src/hooks/useSimulationData.ts`)。

ファイルは、読み込みを終えると末尾で一時停止し、そこから live-follow には戻らない。変わらない記録を live と表示しないためで、再生が末尾に届いたときも一時停止する。このため読み込みを終えたファイルのチャートは、DuckDB から描く。読み込みの途中は live-follow で、届いた chunk を ChartBuffer と TrailBuffer で描く。

### ファイル source のメモリ

読み込んだ点は、TrailBuffer の JS の object と DuckDB の行と GPU の頂点 buffer になり、どれも点数に比例する。Chromium で衛星 1 機の CSV を読み込むと、page の JS heap は 30 万点で 237 MB、100 万点で 582 MB 増えた (1 点あたり約 0.5 KB。DuckDB の Worker の memory は含まない)。ファイルの全体を持つので、メモリには上限を置かない。その代わり、点数が多いファイルでは、メモリを多く使うことを画面に出す (閾値と測定は `viewer/src/sources/fileSize.ts`)。`orts run` の既定 (出力の間隔 10 s で 1 周) では 1 衛星あたり数百点で、閾値に届くのは、細かい間隔か長い期間で回した出力である。

### 一貫性の定義

JS バッファと DuckDB の完全一致は求めない。
「live source が正、DuckDB は eventually consistent cache」と定義する。
ストリームのとき、DuckDB は compaction で古いデータが間引かれうる (ファイル source では compaction しない)。
チャートは 1 回の描画で ChartBuffer と DuckDB のどちらか一方だけを読み、両者をつなぎ合わせない。

### 再接続時の履歴転送

履歴転送はシム時間に対して定数コストになるよう設計する。

- 接続時の history はダウンサンプル済み overview (per-entity 上限つき) を返し、シム時間に依存しない
- live state のみ push し、過去データの詳細は client が query_range で pull する。サーバーは client の表示ウィンドウを知らない (必要な範囲は client が必要なタイミングで pull する)
- 表示範囲を有限 (`timeRange`) にしているとき、client は接続後に衛星ごとに 1 回 query_range を投げ、その範囲の高解像度データを取得する。全期間表示では overview のまま描き、zoom したときに pull する

### uneri の責務境界

| 責務 | 所属 |
|---|---|
| ChartBuffer / IngestBuffer / DuckDB ingest・query / TimeSeriesChart (汎用時系列基盤) | uneri |
| source 切替ポリシー / Source layer / useSourceRuntime (orts 固有のデータ配線) | viewer |

## Viewer 表示アーキテクチャ

Source から流れてくる同じデータを、**軌道** と **姿勢** の 2 系統で表示する。
軌道表示は中心天体と複数機体の軌跡を見る。姿勢表示は 1 機を原点に固定し、向きだけを見る。
入力側にモード切替を持たないのに対し表示側に系統があるのは、見たい量が違えば空間スケールも
カメラも scene の中身も変わるためである。

### 兄弟 scene として分ける

2 系統は 1 つの scene を boolean で切り替えるのではなく、独立した scene として持つ。

| 観点 | 軌道表示 | 姿勢表示 |
|---|---|---|
| 主データ | 複数機体の位置・軌跡 | 単一機体の姿勢 |
| 必須の入力 | position | attitude |
| 空間スケール | 中心天体半径 | 機体の見かけの大きさ |
| frame の原点 | 中心天体または機体 | 常に機体 |

`showCentralBody` のような boolean を足すと 1 つの scene の中に 2 つの実行モードができ、
ある経路がどちらのモードで通るのかを読むために scene 全体を追う必要が出る。

### 共有するのは primitive で、scene graph ではない

2 系統が共有するのは次の 3 層に限る。

| 層 | 内容 |
|---|---|
| 描画 primitive | scene 座標と表示フレーム済み quaternion を受け取る機体表示・方向ベクトル |
| 表示フレーム変換 | 慣性系の向きを scene の軸へ移す純関数 |
| UI leaf | 参照フレームの選択、表示のトグル、凡例 |

### 姿勢は「無い」「使えない」「使える」の 3 状態で運ぶ

サンプルが姿勢を名乗らないことと、名乗ったが回転として使えないことは別の事実である。
前者は軌道表示では通常のことで、マーカーは位置マーカーとして描く。後者は
quaternion が回転を名乗らなかった (成分が欠けている、ノルムが 0、非有限) 場合で、
登録モデルを描かない・向きを示さない形のマーカーにする・環境の拡大率をそちらに合わせる、
という 3 つの帰結が同時に成り立たなければならない。

この 3 状態は 1 つの型で表し、resolver が 1 箇所で決める。消費側はその状態を読むだけにする。
「使える quaternion か」と「claim したのに使えないか」を別々の述語として置くと、
消費側がその 2 つを組み合わせて 3 状態を再導出することになり、組み合わせ方を書く場所が
増えるたびに同じ取りこぼしが起きる (#451 で 1 件ずつ見つかった欠陥の構造がこれである)。

公開境界でも同じ 3 状態を運ぶ。`attitude` を「quaternion か undefined」で表すと、
embedder から見て claim と absence の区別が無くなり、adapter 側で「4 成分すべて NaN」
のような符号化に頼ることになる。符号化は adapter ごとに再発する。

### 位置と姿勢と方向ベクトルは同じ表示フレームから導く

scene に置く量はすべて 1 つの表示フレーム (慣性 / 天体固定 / 局所軌道) から導出する。
位置だけを回して姿勢を慣性系のまま置くと、同じ画面の中で 2 つの規約が混ざる。

太陽方向は照明が計算した表示フレーム済みの値を再利用し、矢印側で計算し直さない。
同じ量を二度計算すると、時刻の量子化やフレーム選択の食い違いがそのまま画面に出る。

### 方向ベクトルの計算をどちらが持つか

viewer が手元のデータだけで解ける量 (太陽方向は epoch と時刻、nadir は位置) は viewer で計算する。
環境モデルを必要とする量 (地磁気) はサーバーが計算して state メッセージに載せる。
境界は「viewer が持っていないモデルを要するか」で決まる。

### 方向ベクトルの寸法は機体の見かけの大きさに比例させる

矢印の長さと太さは画面上一定にせず、機体の見かけの大きさに対する固定比とする。
ズームで機体と一緒に拡大縮小するため機体に対する比率が保たれ、毎フレーム カメラ距離を
測る必要もない。機体の中心から始めるとモデルの内部に入るので、始点を機体の外へずらす。

### 方向ベクトルを描く対象

軌道表示では機体中心の表示になっている 1 機だけに描く。全機に描くと画面が埋まり、
中心天体中心の表示では中心天体そのものが見えているので nadir は情報を増やさない。

どの向きを描くかは scene の表示方針であり、機体の物理状態ではない。
機体ごとの state に表示フラグを持たせず、scene のオプションとして持つ。
