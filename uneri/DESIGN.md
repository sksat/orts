# uneri Design Doc

uneri は DuckDB-WASM + uPlot ベースの汎用時系列チャートライブラリ。
スキーマ駆動設計で、カラム定義と derived SQL 式を宣言するだけで、データ取り込み・downsampling・チャート描画を処理する。

## 設計原則

- **スキーマ駆動**: `TableSchema` で base columns + derived SQL を宣言。テーブル作成・insert・query・chart 列定義が全て schema から自動生成される
- **DuckDB はローカルキャッシュ**: リアルタイム表示のクリティカルパスには置かない。履歴クエリ・downsampling・compaction 用のストア
- **リアルタイムは JS バッファ直結**: ChartBuffer（列指向 ring buffer）から uPlot.setData() へ直接渡す。DuckDB のクエリレイテンシをバイパス
- **derived は row-local only**: `DerivedColumn.sql` は行ローカルな式のみ（window 関数・集約・相関サブクエリは不可）。incremental query の正当性を保証するための制約

## アーキテクチャ

```
データ到着（push/pushMany）
  │
  ├→ ChartBuffer (列指向 ring buffer)
  │    - t + metric ごとの Float64Array
  │    - live 表示用: WS 到着 → 即座に setData()
  │    - getWindow(tMin, tMax) で表示範囲を返す
  │
  └→ IngestBuffer → DuckDB (バッチ insert)
       - useTimeSeriesStore の tick ループで定期的に drain → INSERT
       - 表示には使わない（バックグラウンド蓄積）
       - 履歴クエリ: queryDerived (downsampled) / queryDerivedIncremental (hot path)
       - compaction: 古いデータを間引いてメモリ制御
```

### データ投入パターン

IngestBuffer は以下の投入パターンを全てサポートする:

| パターン | API | 例 |
|---|---|---|
| ストリーミング | `push()` 逐次 | WS からの state メッセージ |
| 一括投入 | `markRebuild(points)` | 接続時の history |
| 一括 + ストリーミング | `markRebuild()` → `push()` | 過去データ表示しつつリアルタイム追加 |
| チャンク投入 | `markRebuild([])` → `push()` を繰り返し | ファイル読み込み (Worker からのチャンクパース結果) |

`markRebuild(data)` 後の `push(point)` は `point.t > max(data.t)` でなければならない（時刻単調増加契約）。

チャンク投入は、最初の点を push する前に `markRebuild([])` を呼ぶ。テーブルは読み込みをまたいで残るので、前の読み込みの行をこれで置き換える。その後の `push()` は、Worker が rebuild を受け取る前なら rebuild の行に、受け取った後なら追記の行になり、どちらでも全点がテーブルに入る。

### チャートデータソースの選択

| 状態 | データソース |
|---|---|
| live-follow | ChartBuffer (JS) |
| paused / seek（coverage 内） | ChartBuffer (JS) |
| zoom（coverage 外） | DuckDB (downsampled query) |
| 一括投入済み / ストリーミング停止後 | DuckDB |

切り替え条件: `requestedRange ⊆ chartBuffer.coverage` なら JS バッファ、はみ出したら DuckDB。

## モジュール構成

```
uneri/src/
  types.ts              # TimePoint, ColumnDef, DerivedColumn, TableSchema, ChartDataMap
  index.ts              # public exports

  db/
    duckdb.ts           # DuckDB-WASM 初期化
    IngestBuffer.ts     # drain パターンのステージングバッファ
    store.ts            # SQL ビルダー + クエリ実行 (create/insert/query/compact)

  hooks/
    useDuckDB.ts        # DuckDB 接続管理 hook
    useTimeSeriesStore.ts  # cold/hot tick ループ hook

  components/
    TimeSeriesChart.tsx # uPlot ラッパー。新しいデータでは作り直さず setData し、ドラッグ中は横軸を動かさない

  utils/
    chartViewport.ts    # binary search (lowerBound/upperBound) + viewport slicing
    mergeChartData.ts   # cold + hot マージ + left-edge trim
    alignTimeSeries.ts  # multi-table 時系列アライメント
```

## 型設計

### TableSchema

```typescript
interface TableSchema<T extends TimePoint> {
  tableName: string;
  columns: ColumnDef[];        // DuckDB に保存する base columns
  derived: DerivedColumn[];    // SELECT 時に SQL 式で計算する派生量
  toRow(point: T): (number | null)[];
}
```

- `columns` はデータの物理表現（DuckDB テーブル定義）
- `derived` はクエリ時の論理表現（SQL SELECT 式）
- `toRow` は型 T → SQL VALUES 行への変換

### ChartDataMap

```typescript
type ChartDataMap = {
  t: Float64Array;
  [derivedName: string]: Float64Array;
};
```

queryDerived / queryDerivedIncremental / mergeChartData の共通出力型。
uPlot の AlignedData に変換して描画。

## DuckDB クエリ戦略

### Full query (queryDerived) — cold path

時間バケット分割 + ROW_NUMBER による downsampling。maxPoints 件に間引く:

1. `WHERE t >= tMin` でフィルタ
2. 時間範囲を maxPoints 個の等間隔バケットに分割
3. 各バケットの最初の点を選択
4. 最新点を UNION で保証

計算コストが高いため、5-10 秒間隔または明示的トリガーで実行。

### Incremental query (queryDerivedIncremental) — hot path

downsampling なしの軽量クエリ。`WHERE t > coldTMax ORDER BY t`。
毎 tick 実行。cold snapshot 以降の新着データのみ取得。

### query の窓 (timeRange と fetchWindow)

`timeRange` だけを渡すと、窓はデータの最新時刻に追従する (`[latestT - timeRange, ∞)`)。
最新でない時刻を表示する consumer は `fetchWindow` で区間 `[tMin, tMax]` を渡し、cold / hot の両方をその区間に限る。
Worker は渡された区間の行を返すだけで、表示時刻での切り出しは consumer が行う。

`fetchWindow` が動いても、実行中の query の結果は捨てずに送り、次の tick で新しい区間を query する。
再生中は区間が動き続けるため、捨てると query が区間の移動より遅い間は何も表示されない。

### cold/hot マージ

```
cold (downsampled, ~2000 点) + hot (full-res, ~数十点)
  → mergeChartData() で concat
  → trimChartDataLeft() で左端を O(1) trim (subarray)
  → setData()
```

### Compaction

長時間実行時のメモリ制御。NTILE バケットで古いデータを間引く:
- `maxRows` 超過で発火
- `keepRecentRows` 件は full-resolution で保持
- 残りを `targetOldRows` 件に downsampling

compaction は終わりの無いストリームのためにある。ファイルのように終わりのあるデータでは、hook の `compaction: false` で止め、全行を保持する。Worker は読み込みをまたいで生きるので、この設定は Worker の生存中に切り替えられる。

## 契約

### DuckDB-wasm の取得元は呼び出し側が渡す

uneri は DuckDB-wasm の worker と wasm の URL を自分では決めない。
DuckDB を起動する API (`initDuckDB`、`useDuckDB`、`useTimeSeriesStoreWorker`、worker client と worker の init message) はすべて `DuckDBInitOptions.bundles` を必須で受け取り、無ければ fetch の前に失敗する。
jsDelivr CDN を使うのは、呼び出し側が `getJsDelivrBundles()` を渡したときだけである。

既定の取得元を CDN にすると、インターネット接続の無い環境では DuckDB が起動しない。
既定の取得元として wasm を uneri の package に同梱する案は採らなかった。
wasm は eh が 34 MB、mvp が 39 MB あり、consumer が依存として入れる `@duckdb/duckdb-wasm` と同じファイルを npm に二重に載せることになるからである。
URL の解決は consumer の bundler に任せる (Vite なら `?url` import)。

### t の単調増加

`IngestBuffer` に push されるデータの `t` は strictly increasing でなければならない。
hot path の `WHERE t > coldTMax` による重複回避、`lowerBound` によるバイナリサーチ、cold + hot の単純 concat が全てこの前提に依存する。

dev-mode assert で違反を検出する。

### derived は row-local

`DerivedColumn.sql` は同一行のカラムのみを参照する式でなければならない。
`LAG`, `LEAD`, `AVG(...) OVER`, `ROW_NUMBER OVER` 等の window 関数は不可。
incremental query で部分的な行集合に対して評価しても、full query と同じ結果になることを保証するための制約。
