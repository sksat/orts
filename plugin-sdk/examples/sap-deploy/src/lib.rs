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
            // 期限を過ぎて初めて見えた線は、展開が間に合わなかったものとして扱う。
            let in_time = elapsed <= cfg.timeout;
            waiting.retain(|name| {
                let is_open = input
                    .discrete_inputs
                    .iter()
                    .any(|line| line.name == *name && line.value);
                if is_open && in_time {
                    report(name, "deployed", elapsed);
                } else if elapsed >= cfg.timeout {
                    report(name, "timed-out", elapsed);
                }
                !is_open && elapsed < cfg.timeout
            });
        }
        Ok(())
    }
}

bindings::export!(Component with_types_in bindings);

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
    fn a_negative_moment_limit_is_a_config_error() {
        let error = Config::from_json(r#"{"max_moment": -1}"#).err().unwrap();
        assert!(error.contains("max_moment"), "{error}");
        assert!(Config::from_json(r#"{"max_moment": 0}"#).is_ok());
    }
}
