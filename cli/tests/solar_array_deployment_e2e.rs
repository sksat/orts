//! CLI E2E: flight software deploys two solar array paddles, one of which gets
//! stuck, and tells them apart by its limit switch and its own timeout.
//!
//! Runs the `sap-deploy` example with the config it ships, so the config keys,
//! the plugin interface and the control loop are all the real ones. Skips when
//! the guest has not been built.

#![cfg(feature = "plugin-wasm")]

use std::path::{Path, PathBuf};
use std::process::Command;

fn orts_binary() -> String {
    if let Ok(path) = std::env::var("ORTS_BIN") {
        return path;
    }
    option_env!("CARGO_BIN_EXE_orts")
        .map(str::to_owned)
        .expect("neither ORTS_BIN nor CARGO_BIN_EXE_orts is set")
}

/// The directory of the `sap-deploy` example, or `None` without its guest.
fn example() -> Option<PathBuf> {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../plugin-sdk/examples");
    let wasm = examples.join("target/wasm32-wasip1/release/orts_example_plugin_sap_deploy.wasm");
    if !wasm.exists() {
        eprintln!(
            "WASM not found: {}\nBuild: cd plugin-sdk/examples && cargo component build -p orts-example-plugin-sap-deploy --release",
            wasm.display()
        );
        return None;
    }
    Some(examples.join("sap-deploy"))
}

/// The time and the columns named `names` of each sample in `csv`.
fn columns<const N: usize>(csv: &str, names: [&str; N]) -> Vec<(f64, [f64; N])> {
    let header = csv
        .lines()
        .find_map(|line| line.strip_prefix("# entity,"))
        .unwrap_or_else(|| panic!("no header in {csv}"));
    let header: Vec<&str> = std::iter::once("entity").chain(header.split(',')).collect();
    let index = names.map(|name| {
        header
            .iter()
            .position(|column| *column == name)
            .unwrap_or_else(|| panic!("no {name} in {header:?}"))
    });
    csv.lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
        .map(|line| {
            let row: Vec<&str> = line.split(',').collect();
            let number = |i: usize| row[i].parse::<f64>().expect(line);
            (number(1), index.map(number))
        })
        .collect()
}

#[test]
fn flight_software_deploys_and_notices_the_paddle_that_got_stuck() {
    let Some(example) = example() else { return };
    let binary = orts_binary();
    let output = Command::new(&binary)
        .current_dir(example)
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

/// The recording says where the joints really were, which the flight software is not
/// told: both turn alike, and one of them stops at 35 of its 90 deg.
#[test]
fn the_recording_has_the_angle_of_each_hinge_and_the_failure() {
    let Some(example) = example() else { return };
    let binary = orts_binary();
    let rrd = std::env::temp_dir().join(format!("orts_sap_deploy_{}.rrd", std::process::id()));
    let orts = |args: &[&str]| {
        let output = Command::new(&binary)
            .current_dir(&example)
            .args(args)
            .output()
            .unwrap_or_else(|e| panic!("failed to execute {binary}: {e}"));
        let log = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "orts {args:?} failed: {log}");
        String::from_utf8(output.stdout).expect("UTF-8")
    };
    let rrd_path = rrd.to_str().expect("UTF-8");
    orts(&["run", "--config", "orts.toml", "--output", rrd_path]);
    let from_rrd = orts(&["convert", rrd_path, "--format", "csv"]);
    std::fs::remove_file(&rrd).ok();
    let direct = orts(&[
        "run",
        "--config",
        "orts.toml",
        "--output",
        "stdout",
        "--format",
        "csv",
    ]);

    // When the flight software of the example releases them, having slowed the body.
    let released = 137.0;
    let quarter_turn = std::f64::consts::FRAC_PI_2;
    let stuck = 35.0 / 90.0;
    for csv in [from_rrd, direct] {
        let samples = columns(
            &csv,
            [
                "joint.sap_py_hinge.rotation_rad",
                "joint.sap_my_hinge.rotation_rad",
                "mechanism.sap_py.faulted",
                "mechanism.sap_my.faulted",
            ],
        );
        assert!(samples.iter().any(|(t, _)| *t < released));
        assert!(samples.iter().any(|(t, _)| *t > released + 30.0));
        for (t, [py, my, py_faulted, my_faulted]) in samples {
            // 90 deg in 30 s.
            let turned = ((t - released) / 30.0).clamp(0.0, 1.0);
            for (actual, expected) in [(py, turned), (my, turned.min(stuck))] {
                assert!(
                    (actual - expected * quarter_turn).abs() < 1e-9,
                    "{actual} at t = {t}"
                );
            }
            let my_stopped = if turned >= stuck { 1.0 } else { 0.0 };
            assert_eq!([py_faulted, my_faulted], [0.0, my_stopped], "t = {t}");
        }
    }
}
