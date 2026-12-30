//! CLI E2E: flight software deploys two solar array paddles, one of which gets
//! stuck, and tells them apart by its limit switch and its own timeout.
//!
//! Runs the `sap-deploy` example with the config it ships, so the config keys,
//! the plugin interface and the control loop are all the real ones. Skips when
//! the guest has not been built.

#![cfg(feature = "plugin-wasm")]

use std::path::Path;
use std::process::Command;

fn orts_binary() -> String {
    if let Ok(path) = std::env::var("ORTS_BIN") {
        return path;
    }
    option_env!("CARGO_BIN_EXE_orts")
        .map(str::to_owned)
        .expect("neither ORTS_BIN nor CARGO_BIN_EXE_orts is set")
}

#[test]
fn flight_software_deploys_and_notices_the_paddle_that_got_stuck() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../plugin-sdk/examples");
    let wasm = examples.join("target/wasm32-wasip1/release/orts_example_plugin_sap_deploy.wasm");
    if !wasm.exists() {
        eprintln!(
            "WASM not found: {}\nBuild: cd plugin-sdk/examples && cargo component build -p orts-example-plugin-sap-deploy --release",
            wasm.display()
        );
        return;
    }

    let binary = orts_binary();
    let output = Command::new(&binary)
        .current_dir(examples.join("sap-deploy"))
        .env("RUST_LOG", "off,orts::commands::run=trace")
        .args(["run", "--config", "orts.toml"])
        .args(["--output", "stdout", "--format", "csv"])
        .output()
        .unwrap_or_else(|e| panic!("failed to execute {binary}: {e}"));
    let log = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "orts run failed: {log}");

    // What the flight software told the ground, in order.
    let reports: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("downlink payload"))
        .collect();
    assert_eq!(reports.len(), 2, "{log}");
    for (report, expected) in reports.iter().zip([
        ["\"sap_py.open\"", "\"deployed\"", "Number(30.0)"],
        ["\"sap_my.open\"", "\"timed-out\"", "Number(60.0)"],
    ]) {
        for part in expected {
            assert!(report.contains(part), "no {part} in {report}");
        }
    }
}
