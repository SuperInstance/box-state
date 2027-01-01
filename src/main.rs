//! box-state CLI: label / json / watch / energy -- cmd

use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("label");
    match cmd {
        "label" => {
            println!("{}", box_state::Snapshot::collect().label());
        }
        "json" => {
            println!("{}", box_state::Snapshot::collect().to_json());
        }
        "watch" => {
            let n: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(10);
            let ms: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(2000);
            for _ in 0..n {
                let s = box_state::Snapshot::collect();
                println!("{:.3} {}", s.unix_ts, s.label());
                std::thread::sleep(std::time::Duration::from_millis(ms));
            }
        }
        "energy" => {
            // energy [--interval-ms N] [--json] -- cmd args...
            let mut ms = 10u64;
            let mut json_out = false;
            let mut i = 1;
            while i < args.len() && args[i] != "--" {
                if args[i] == "--interval-ms" {
                    if let Some(v) = args.get(i + 1).and_then(|s| s.parse().ok()) {
                        ms = v;
                    }
                    i += 1;
                } else if args[i] == "--json" {
                    json_out = true;
                }
                i += 1;
            }
            let Some(rest) = args.get(i + 1..) else {
                eprintln!("usage: box-state energy [--interval-ms N] -- CMD ARGS...");
                return ExitCode::from(2);
            };
            if rest.is_empty() {
                eprintln!("usage: box-state energy [--interval-ms N] -- CMD ARGS...");
                return ExitCode::from(2);
            }
            let before = box_state::Snapshot::collect();
            let guard = box_state::ThermalGuard::default();
            if let Err(e) = guard.check(&before) {
                eprintln!("thermal guard refuses to start: {e}");
                return ExitCode::from(3);
            }
            let meter = box_state::EnergyMeter::start(ms);
            let status = Command::new(&rest[0]).args(&rest[1..]).status();
            let report = meter.stop();
            let after = box_state::Snapshot::collect();
            return match status {
                Ok(st) => {
                    println!(
                        "RESULT cmd={:?} exit={:?} wall_s={:.3} samples={}",
                        rest,
                        st.code(),
                        report.wall_s,
                        report.samples
                    );
                    for (k, v) in &report.joules {
                        println!("RESULT rail={k} joules={v:.3}");
                    }
                    println!("RESULT rails={}", report.rails_detected);
                    println!("RESULT mean_total_w={:.2}", report.mean_total_w);
                    println!("RESULT before: {}", before.label());
                    println!("RESULT after:  {}", after.label());
                    // 0.2.0 (grid PoC F1): --json appends the box-state-energy/v1
                    // report AFTER the RESULT lines, which stay byte-compatible.
                    if json_out {
                        println!("{}", report.to_json(rest, st.code(), ms, &before, &after));
                    }
                    if st.success() {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::from(1)
                    }
                }
                Err(e) => {
                    eprintln!("spawn failed: {e}");
                    ExitCode::from(2)
                }
            };
        }
        "tenancy" => {
            // tenancy [--watch N] [--interval-ms MS] [--load-ratio F]
            //         [--mem-min-gib F] [--gpu-busy-pct F] [--no-cotenants]
            //         [--no-ollama]
            // Prints one box-state-tenancy/v1 JSON line per sample (default 1).
            // Exit codes for script gating: 0 clean, 10 contended, 20 unknown;
            // over a --watch series the worst sample wins (contended > unknown).
            let mut cfg = box_state::TenancyConfig::default();
            let mut n = 1usize;
            let mut ms = 2000u64;
            let mut i = 1;
            while i < args.len() {
                let a = args[i].as_str();
                if a == "--watch" {
                    n = args.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or(1);
                    i += 1;
                } else if a == "--interval-ms" {
                    if let Some(v) = args.get(i + 1).and_then(|s| s.parse().ok()) {
                        ms = v;
                    }
                    i += 1;
                } else if a == "--load-ratio" {
                    if let Some(v) = args.get(i + 1).and_then(|s| s.parse().ok()) {
                        cfg.load_ratio = v;
                    }
                    i += 1;
                } else if a == "--mem-min-gib" {
                    if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<f64>().ok()) {
                        cfg.mem_available_min_kib = (v * 1024.0 * 1024.0) as u64;
                    }
                    i += 1;
                } else if a == "--gpu-busy-pct" {
                    if let Some(v) = args.get(i + 1).and_then(|s| s.parse().ok()) {
                        cfg.gpu_util_busy_pct = v;
                    }
                    i += 1;
                } else if a == "--no-cotenants" {
                    cfg.cotenant_processes.clear();
                } else if a == "--no-ollama" {
                    cfg.ollama_resident_contends = false;
                } else {
                    eprintln!("tenancy: unknown flag {a}");
                    return ExitCode::from(2);
                }
                i += 1;
            }
            let mut worst = box_state::TenancyLabel::Clean;
            for k in 0..n.max(1) {
                let t = box_state::Tenancy::collect(&cfg);
                println!("{}", t.to_json());
                worst = match (worst, t.label) {
                    (box_state::TenancyLabel::Contended, _)
                    | (_, box_state::TenancyLabel::Contended) => box_state::TenancyLabel::Contended,
                    (box_state::TenancyLabel::Unknown, _)
                    | (_, box_state::TenancyLabel::Unknown) => box_state::TenancyLabel::Unknown,
                    _ => box_state::TenancyLabel::Clean,
                };
                if k + 1 < n.max(1) {
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                }
            }
            return ExitCode::from(worst.exit_code());
        }
        "--help" | "-h" | "help" => {
            println!("box-state [label|json|watch [N] [ms]|energy [--interval-ms N] [--json] -- CMD ARGS...|tenancy [--watch N] [--interval-ms MS] [--load-ratio F] [--mem-min-gib F] [--gpu-busy-pct F] [--no-cotenants]]\n\nRESULT lines are grep-friendly for quest scripts and tapes.\nenergy --json appends a box-state-energy/v1 JSON report after the RESULT lines.\ntenancy prints box-state-tenancy/v1 JSON; exit 0=clean 10=contended 20=unknown (worst sample wins over --watch).");
        }
        other => {
            eprintln!("unknown command {other}");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}
