---
title: "Apollo 11 軌道シミュレーション"
description: "Apollo 11 全行程の軌道シミュレーションと 3D 可視化"
locale: ja
---

# Apollo 11 Trajectory Example

Apollo 11 ミッション全行程の軌道シミュレーションと 3D 可視化。

## 動画

https://github.com/sksat/orts/releases/download/v0.1.1/apollo11_combined.mp4

> Overview（上）+ 宇宙船視点（下）の 3 分間アニメーション。
> 地球周回 → TLI → 月遷移 → LOI → 月周回 → TEI → 地球帰還。
> v0.1.1 の計算結果から作ったもので、下の表の計算とは軌道が異なる。

## シミュレーション (Rust)

地球周回軌道への投入から突入直前 (高度 400,000 ft) までを、途中で状態を置き直さずに 1 本の軌道として計算し、NASA が公表した各時点の状態と比べる。
重力は地球 (J2〜J4 を含む)・月・太陽で、地球と月のうち近いほうを中心に積分する。
噴射は実際の長さだけ続き、その間に質量が減る。

| 区分 | 内容 |
|---|---|
| 入力 | 軌道投入時の状態、各噴射の時刻と長さ、分離噴射・LOI-1・LOI-2 の ΔV (乗員に読み上げた値の向きと、実績の大きさ) |
| 求解 | TLI (分離噴射の直前の状態に合わせる)、MCC-2 (LOI-1 の位置)、TEI (MCC-5 なしで着くはずだった位置)、MCC-5 (実際の突入位置) |
| 比較 | 求めた ΔV、各時点の位置・速度・経路角・方位角、月周回軌道の高度 |

主な結果:

| 量 | 計算 | NASA | 差 |
|---|---:|---:|---:|
| TLI の ΔV | 10,434.7 ft/s | 10,441.0 ft/s | −6.3 ft/s |
| MCC-2 の ΔV | 21.1 ft/s | 20.9 ft/s | +0.2 ft/s |
| MCC-2 後の月への最接近の高度 | 60.5 海里 | 61.5 海里 | −1.0 海里 |
| LOI-1 点火時の速さ | 8,254.0 ft/s | 8,250.0 ft/s | +4.0 ft/s |
| LOI-1 後の軌道 (遠月点 × 近月点) | 168.9 × 59.4 海里 | 169.7 × 60.0 海里 | −0.8、−0.6 海里 |
| LOI-2 後の軌道 (遠月点 × 近月点) | 64.4 × 52.3 海里 | 66.1 × 54.5 海里 | −1.7、−2.2 海里 |
| TEI の点火時刻 (GET) | 135:17:33 | 135:23:42 | −6 分 9 秒 |
| TEI の ΔV | 3,270.8 ft/s | 3,279.0 ft/s | −8.2 ft/s |
| MCC-5 の ΔV | 4.7 ft/s | 4.8 ft/s | −0.1 ft/s |
| 突入時の速さ | 36,193.3 ft/s | 36,194.4 ft/s | −1.1 ft/s |
| 突入時の経路角 | −6.471° | −6.48° | +0.009° |

TEI の点火は、公表された経度の上を通る時刻に合わせている。
LOI-2 後の軌道が公表値より約 2 海里低く、周回が速いので、28 周後には 6 分早くその経度に来る。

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
