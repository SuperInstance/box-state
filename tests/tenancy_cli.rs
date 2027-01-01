//! `box-state tenancy` CLI: JSON shape, exit-code contract, --watch series.

fn run(args: &[&str]) -> (Option<i32>, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_box-state"))
        .args(args)
        .output()
        .expect("run box-state");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

#[test]
fn tenancy_json_and_live_exit_code() {
    let (code, out) = run(&["tenancy"]);
    assert!(
        matches!(code, Some(0) | Some(10) | Some(20)),
        "code {code:?} out {out}"
    );
    let line = out.lines().next().expect("one JSON line");
    assert!(
        line.starts_with("{\"schema\":\"box-state-tenancy/v1\",\"tenancy\":\""),
        "{line}"
    );
    assert!(
        line.contains("\"sampler_version\":\"tenancy-sampler/v1\""),
        "{line}"
    );
    assert!(
        line.contains("\"thresholds_used\":{\"load_ratio\":0.500"),
        "{line}"
    );
    assert!(
        line.contains("\"hostname\":"),
        "linux boxes expose hostname: {line}"
    );
    // exit code agrees with the label printed
    let want = match code.unwrap() {
        0 => "clean",
        10 => "contended",
        _ => "unknown",
    };
    assert!(line.contains(&format!("\"tenancy\":\"{want}\"")), "{line}");
}

#[test]
fn tenancy_exit_codes_gate_scripts() {
    // Force pressure deterministically: a 999999 GiB memory floor is never
    // met → contended → exit 10, whatever the box is doing.
    let (code, out) = run(&["tenancy", "--mem-min-gib", "999999"]);
    assert_eq!(code, Some(10), "out {out}");
    // Relax every threshold and unarm every hint → clean → exit 0
    // (on Linux /proc is always readable, so Unknown is unreachable here;
    // the Unknown path is pinned in the lib KATs).
    let (code, out) = run(&[
        "tenancy",
        "--load-ratio",
        "999999",
        "--mem-min-gib",
        "0",
        "--gpu-busy-pct",
        "100",
        "--no-cotenants",
        "--no-ollama",
    ]);
    assert_eq!(code, Some(0), "out {out}");
    // bad flag → 2
    let (code, _) = run(&["tenancy", "--bogus"]);
    assert_eq!(code, Some(2));
}

#[test]
fn tenancy_watch_series() {
    let (code, out) = run(&[
        "tenancy",
        "--watch",
        "3",
        "--interval-ms",
        "20",
        "--load-ratio",
        "999999",
        "--mem-min-gib",
        "0",
        "--gpu-busy-pct",
        "100",
        "--no-cotenants",
        "--no-ollama",
    ]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3, "3 samples: {out}");
    assert_eq!(code, Some(0));
    for l in &lines {
        assert!(l.starts_with("{\"schema\":\"box-state-tenancy/v1\""), "{l}");
    }
    // sampled_at strictly increases over the series (same ms rounding is fine
    // to be non-decreasing; intervals make a real advance overwhelmingly
    // likely — assert non-decreasing to stay deterministic)
    let ts: Vec<f64> = lines
        .iter()
        .map(|l| {
            let k = "\"sampled_at\":";
            let i = l.find(k).unwrap() + k.len();
            let end = l[i..].find(',').unwrap();
            l[i..i + end].parse().unwrap()
        })
        .collect();
    assert!(ts[0] <= ts[1] && ts[1] <= ts[2], "{ts:?}");
}
