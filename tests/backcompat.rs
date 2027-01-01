//! 0.2.0 surface pin (0.3.0 is strictly additive).
//!
//! These goldens were derived from the published 0.2.0 code paths, which
//! 0.3.0 does not touch: if any 0.2 behavior changes, these break loudly.

use box_state::{EnergyReport, Snapshot, ThermalGuard};
use std::collections::BTreeMap;

fn synth() -> Snapshot {
    let mut s = Snapshot {
        unix_ts: 1798684059.642,
        load: Some((8.1, 7.0, 6.0)),
        ..Default::default()
    };
    s.rails_uw.insert("VDD_GPU".into(), 24_300_000);
    s.thermals_mC
        .insert("tj-thermal".into(), (57_100, Some(80_000)));
    s.freqs_hz.insert("gpu-gpc-0".into(), 1_575_000_000);
    s.mem_available_kib = Some(50 * 1024 * 1024);
    s
}

#[test]
fn snapshot_json_byte_identical_to_0_2_0() {
    let expected = "{\"schema\":\"box-state/v1\",\"unix_ts\":1798684059.642,\"load\":[8.10,7.00,6.00],\"rails_uw\":{\"VDD_GPU\":24300000},\"thermals_mC\":{\"tj-thermal\":{\"temp\":57100,\"trip\":80000}},\"freqs_hz\":{\"gpu-gpc-0\":1575000000},\"freqs_khz\":{\"gpu-gpc-0\":1575000},\"mem_total_kib\":null,\"mem_available_kib\":52428800,\"swap_free_kib\":null}";
    assert_eq!(synth().to_json(), expected);
}

#[test]
fn snapshot_label_byte_identical_to_0_2_0() {
    assert_eq!(
        synth().label(),
        "load=8.1 tj-thermal=57.1C gpu-gpc=1575MHz vdd_gpu=24.3W avail=50.0G"
    );
    // the empty-snapshot fallback is unchanged too
    assert_eq!(Snapshot::default().label(), "box-state: no sources");
    assert_eq!(Snapshot::default().avail_gib(), 0.0);
}

#[test]
fn api_surface_compiles_unchanged() {
    // Compile-time API pin: everything 0.2.0 exported still exists with the
    // same signatures (functions are exercised by the lib tests; this test
    // exists so *removing or renaming* anything breaks here even if the
    // feature tests were updated).
    let _ = box_state::parse_loadavg;
    let _ = box_state::parse_meminfo;
    let _ = box_state::rail_uw;
    let _ = box_state::normalize_freq_hz;
    let _ = box_state::scan_hwmon;
    let _ = box_state::scan_thermals;
    let _ = box_state::scan_devfreq;
    let _: fn() -> Snapshot = Snapshot::collect;
    let s = synth();
    let _: String = s.label();
    let _: String = s.to_json();
    let _: f64 = s.avail_gib();
    let g = ThermalGuard::default();
    assert!(g.check(&s).is_ok());
    let rep = EnergyReport {
        joules: BTreeMap::new(),
        wall_s: 1.0,
        samples: 1,
        mean_total_w: 0.0,
        rails_detected: 0,
    };
    let j = rep.to_json(
        &["x".into()],
        Some(0),
        10,
        &Snapshot::default(),
        &Snapshot::default(),
    );
    assert!(j.starts_with("{\"schema\":\"box-state-energy/v1\""), "{j}");
    assert!(!j.contains("tenancy"), "energy JSON must stay 0.2-shaped");
}

#[test]
fn cli_surface_unchanged() {
    let bin = env!("CARGO_BIN_EXE_box-state");
    // json: schema box-state/v1, first key, and NO tenancy key — 0.3 did not
    // leak into the snapshot envelope the fleet-cell sniffer parses.
    let out = std::process::Command::new(bin)
        .arg("json")
        .output()
        .expect("run json");
    assert!(out.status.success());
    let j = String::from_utf8(out.stdout).expect("utf8");
    assert!(
        j.starts_with("{\"schema\":\"box-state/v1\",\"unix_ts\":"),
        "{j}"
    );
    assert!(!j.contains("tenancy"), "{j}");
    // label exits 0
    let out = std::process::Command::new(bin)
        .arg("label")
        .output()
        .expect("run label");
    assert!(out.status.success());
    // unknown subcommand still exits 2
    let out = std::process::Command::new(bin)
        .arg("definitely-not-a-command")
        .output()
        .expect("run bad");
    assert_eq!(out.status.code(), Some(2));
    // help exits 0
    let out = std::process::Command::new(bin)
        .arg("--help")
        .output()
        .expect("run help");
    assert!(out.status.success());
}
