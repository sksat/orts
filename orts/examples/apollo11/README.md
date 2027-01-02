---
title: "Apollo 11 軌道シミュレーション"
description: "Apollo 11 全行程の軌道シミュレーションと 3D 可視化"
locale: ja
---

# Apollo 11 Trajectory Example

Apollo 11 ミッション全行程の軌道シミュレーションと 3D 可視化。

## 動画

https://github.com/user-attachments/assets/a0a27a76-4355-4f28-a241-f472b505b924

> 全体図（左）+ 宇宙船視点（右）の 3 分間アニメーション。
> 地球周回 → TLI → 月遷移 → LOI → 月周回 → TEI → 地球帰還。

## シミュレーション (Rust)

地球周回軌道への投入から突入直前 (高度 122 km) までを、途中で状態を置き直さずに 1 本の軌道として計算し、NASA が公表した各時点の状態と比べる。
重力は地球 (J2〜J4 を含む)・月・太陽で、地球と月のうち近いほうを中心に積分する。
噴射は実際の長さだけ続き、その間に質量が減る。

| 区分 | 内容 |
|---|---|
| 入力 | 軌道投入時の状態、各噴射の時刻と長さ、分離噴射・LOI-1・LOI-2 の ΔV (乗員に読み上げた値の向きと、実績の大きさ) |
| 求解 | TLI (分離噴射の直前の状態に合わせる)、MCC-2 (LOI-1 の位置)、TEI (MCC-5 なしで着くはずだった位置。軌道面を決めるために、MCC-5 の位置にも弱い重みで合わせる)、MCC-5 (実際の突入位置) |
| 比較 | 求めた ΔV、各時点の位置・速度・経路角・方位角、月周回軌道の高度 |

### 精度

NASA が公表した各時点の位置・速度からのずれ:

| 時点 | 位置のずれ | 速度のずれ |
|---|---:|---:|
| TLI 点火 | 21.6 km | 28.3 m/s |
| TLI 終了の 10 秒後 | 4.1 km | 4.2 m/s |
| 分離噴射の直前 | 合わせた | 合わせた |
| MCC-2 点火 | 42.4 km | 0.4 m/s |
| LOI-1 点火 | 合わせた | 1.5 m/s |
| LOI-1 終了 | 1.2 km | 2.8 m/s |
| LOI-2 点火 | 56.8 km | 50.7 m/s |
| TEI 点火 (公表より 6 分 10 秒早い) | 20.0 km | — |
| MCC-5 点火 | 371.2 km (弱い重みで合わせた) | 2.7 m/s |
| 司令船と機械船の分離 | 28.5 km | 26.8 m/s |
| 突入 (高度 122 km) | 合わせた | 7.9 m/s |

「合わせた」は、そこに着くように噴射の向きと大きさを決めたことを示す。
公表値は緯度・経度が 0.01° 刻みなので、地球から遠い MCC-2 では約 26 km、MCC-5 では約 39 km までのずれは区別できない。
TLI 点火・LOI-2 点火・分離の速度のずれは、大半が進む向きの違いで、軌道上の位置がずれている分だけ向きが変わる。
速さの差は順に 4.4・1.3・0.3 m/s。

噴射の大きさと、噴射後の軌道:

| 量 | 計算 | NASA | 差 |
|---|---:|---:|---:|
| TLI の ΔV | 3,180.5 m/s | 3,182.4 m/s | −1.9 m/s |
| MCC-2 の ΔV | 6.42 m/s | 6.37 m/s | +0.05 m/s |
| MCC-2 後の月への最接近の高度 | 112.0 km | 113.9 km | −1.9 km |
| LOI-1 後の軌道 (遠月点 × 近月点) | 312.9 × 110.1 km | 314.3 × 111.1 km | −1.4、−1.1 km |
| LOI-2 後の軌道 (遠月点 × 近月点) | 119.3 × 96.8 km | 122.4 × 100.9 km | −3.1、−4.1 km |
| TEI の ΔV | 996.9 m/s | 999.4 m/s | −2.5 m/s |
| MCC-5 の ΔV | 1.42 m/s | 1.46 m/s | −0.04 m/s |
| 突入時の速さ | 11,031.7 m/s | 11,032.1 m/s | −0.3 m/s |
| 突入時の経路角 | −6.471° | −6.480° | +0.009° |

TEI の点火は、公表された経度の上を通る時刻に合わせている。
LOI-2 後の軌道が公表値より 3〜4 km 低く、周回が速いので、28 周後には 6 分早くその経度に来る。
公表された点火時刻で比べると、位置のずれは約 880 km になる。

計算に含めていないもの:

- 月の重力場のむら、着陸船の切り離しとドッキング、姿勢制御の噴射
- 打上げから軌道投入までと、突入後の揚力を使う飛行

すべての比較と許容差は実行時に表示される。
出典は [`nasa.rs`](https://github.com/sksat/orts/blob/main/orts/examples/apollo11/nasa.rs) にまとめてある (Apollo 11 Mission Report SP-238、Apollo by the Numbers SP-4029 など)。

```sh
# シミュレーション実行（RRD 出力）
# `rerun` feature が必要。これがないと apollo11.rrd を書き出さず、
# 下の可視化セクションが入力を得られない。
cargo run --example apollo11 -p orts --features rerun

# テスト（全行程を計算し、NASA の値との差が許容差に入ることを確かめる）
# RRD 出力に依存しないので feature は不要。
cargo test --example apollo11 -p orts
```

## 可視化 (Python + PyVista)

```sh
cd orts/examples/apollo11
uv sync
uv run python plot_3d_pyvista.py --high        # 本番レンダリング (5400 frames, 30fps)
uv run python plot_3d_pyvista.py --low --draft  # 高速プレビュー (900 frames, 5fps)
uv run python plot_3d_pyvista.py --low --frame 90  # 単一フレームデバッグ (GET 90h)
```

### カメラポリシー

`camera_policy.py` — レンダリングから分離されたテスト可能なカメラ制御。

- **地球周回**: 軌道接線 + 地球地平線 pitch + radial-up
- **トランジット**: 近い天体を直視。midpoint で EMA による ~145° 回転平滑化
- **月周回**: 軌道接線 + 月地平線 pitch + radial-up（地平線が常に水平）
- フェーズ間は sigmoid weight blending + EMA smoothing で滑らかに遷移

```sh
uv run pytest test_camera_policy.py -v  # 20 tests
```
