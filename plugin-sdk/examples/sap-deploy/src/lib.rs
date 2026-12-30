//! 太陽電池パドル (SAP) の展開シーケンス — メインループ型。
//!
//! 1. B-dot 則 `m = +k (ω × B)` で MTQ を駆動し、`|ω|` を落とす。
//! 2. `|ω|` が閾値を下回ったら、MTQ を止めて、SAP の保持解放の出力線を true にする。
//! 3. SAP が開ききったことを示す入力線が全て true になるのを待ち、結果を地上に
//!    報告する。
//!
//! FSW に見えるのは入力線だけで、機構が故障したことは知らされない。`timeout` を
//! 過ぎても true にならない線があれば、その SAP の展開は失敗したと判定する。

use nalgebra::Vector3;
use orts_plugin_sdk::bindings;
use orts_plugin_sdk::msg::{self, NodeId, Value};

use bindings::orts::plugin::tick_io::{send_command, wait_tick};
use bindings::orts::plugin::types::*;

/// FSW → 地上: SAP 1 枚の展開の結果。
const KIND_DEPLOYMENT: &str = "orts.tlm.deployment.v1";

struct Component;

impl bindings::Guest for Component {
    fn metadata(config: String) -> Result<PluginMetadata, String> {
        Ok(PluginMetadata {
            sample_period_s: Config::from_json(&config)?.sample_period,
        })
    }

    fn current_mode() -> Option<String> {
        None
    }

    fn run(config: String) -> Result<(), String> {
        let cfg = Config::from_json(&config)?;

        // 1. 角速度を落とす。
        let start = loop {
            let Some(input) = wait_tick() else {
                return Ok(());
            };
            let omega = read(input.sensors.gyroscopes.first().map(|g| [g.x, g.y, g.z]))
                .ok_or("a gyroscope is required")?;
            if omega.norm() < cfg.omega_threshold {
                break input;
            }
            let b = read(input.sensors.magnetometers.first().map(|m| [m.x, m.y, m.z]))
                .ok_or("a magnetometer is required")?;
            send_command(&Command {
                mtq: Some(MtqCommand::Moments(detumble(&cfg, omega, b))),
                rw: None,
                thruster: None,
                discrete_outputs: vec![],
            });
        };

        // 2. 展開を指令する。MTQ は前回の値が保持されるので、明示的に 0 にする。
        send_command(&Command {
            mtq: Some(MtqCommand::Moments(vec![0.0; 3])),
            rw: None,
            thruster: None,
            discrete_outputs: vec![DiscreteLine {
                name: cfg.release_output,
                value: true,
            }],
        });

        // 3. 入力線を待つ。
        let mut waiting = cfg.open_inputs;
        while let Some(input) = wait_tick() {
            let elapsed = input.t - start.t;
            waiting.retain(|name| {
                let is_open = input
                    .discrete_inputs
                    .iter()
                    .any(|line| line.name == *name && line.value);
                let outcome = outcome(is_open, elapsed, cfg.timeout);
                if let Some(status) = outcome {
                    report(name, status, elapsed);
                }
                outcome.is_none()
            });
        }
        Ok(())
    }
}

bindings::export!(Component with_types_in bindings);

/// 解放から `elapsed` [s] たった時点での 1 本の線の結果。まだ待つなら `None`。
///
/// 期限ちょうどに見えた線は間に合ったものとし、期限を過ぎて初めて見えた線は
/// 時間切れとする。
fn outcome(is_open: bool, elapsed: f64, timeout: f64) -> Option<&'static str> {
    // `elapsed` は時刻の差なので、期限ちょうどの周期でも丸め誤差で前後にずれる。
    const ROUNDING_S: f64 = 1e-6;
    if is_open && elapsed <= timeout + ROUNDING_S {
        Some("deployed")
    } else if elapsed >= timeout - ROUNDING_S {
        Some("timed-out")
    } else {
        None
    }
}

fn read(value: Option<[f64; 3]>) -> Option<Vector3<f64>> {
    value.map(Vector3::from)
}

fn detumble(cfg: &Config, omega: Vector3<f64>, b: Vector3<f64>) -> Vec<f64> {
    (cfg.gain * omega.cross(&b))
        .iter()
        .map(|m| m.clamp(-cfg.max_moment, cfg.max_moment))
        .collect()
}

fn report(name: &str, status: &str, elapsed: f64) {
    msg::send_to(
        NodeId::Ground,
        KIND_DEPLOYMENT,
        msg::key_value([
            ("input", Value::Text(name.to_string())),
            ("status", Value::Text(status.to_string())),
            ("elapsed-s", Value::Number(elapsed)),
        ]),
    );
}

#[derive(serde::Deserialize)]
#[serde(default)]
struct Config {
    sample_period: f64,
    gain: f64,
    max_moment: f64,
    /// 展開を始めてよい角速度 [rad/s]。
    omega_threshold: f64,
    /// SAP の保持を解放する出力線。
    release_output: String,
    /// SAP が開ききると true になる入力線。
    open_inputs: Vec<String>,
    /// 展開を指令してから、失敗と判定するまでの時間 [s]。
    timeout: f64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            sample_period: 1.0,
            gain: 1e7,
            max_moment: 10.0,
            omega_threshold: 0.012,
            release_output: "sap.release".into(),
            open_inputs: Vec::new(),
            timeout: 60.0,
        }
    }
}

impl Config {
    fn from_json(s: &str) -> Result<Self, String> {
        if s.is_empty() {
            return Ok(Self::default());
        }
        let config: Self =
            serde_json::from_str(s).map_err(|e| format!("config parse error: {e}"))?;
        // 負の上限では clamp の範囲が逆転し、panic する。
        if config.max_moment < 0.0 {
            return Err(format!(
                "max_moment must not be negative, got {}",
                config.max_moment
            ));
        }
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_counts_up_to_the_very_tick_of_the_deadline() {
        for (is_open, elapsed, expected) in [
            (false, 59.0, None),
            (true, 59.0, Some("deployed")),
            (true, 60.0, Some("deployed")),
            (false, 60.0, Some("timed-out")),
            (true, 61.0, Some("timed-out")),
        ] {
            assert_eq!(outcome(is_open, elapsed, 60.0), expected, "{elapsed} s");
        }
        // 0.1 s ごとの周期。差は 0.2 より大きくも小さくもなる。
        for elapsed in [(0.1 + 0.2) - 0.1, 0.8 - 0.6] {
            assert_ne!(elapsed, 0.2);
            assert_eq!(outcome(true, elapsed, 0.2), Some("deployed"));
            assert_eq!(outcome(false, elapsed, 0.2), Some("timed-out"));
        }
    }

    #[test]
    fn a_negative_moment_limit_is_a_config_error() {
        let error = Config::from_json(r#"{"max_moment": -1}"#).err().unwrap();
        assert!(error.contains("max_moment"), "{error}");
        assert!(Config::from_json(r#"{"max_moment": 0}"#).is_ok());
    }
}
