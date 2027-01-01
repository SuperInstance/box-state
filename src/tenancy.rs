//! Tenancy: the co-tenancy law as a primitive (0.3.0, additive).
//!
//! The fleet's shared-box measurement hygiene says: every burst gets labeled
//! `clean` or `contended` from box-level signals, contested reps are void or
//! footnoted, bursts stay short. Before 0.3.0 that law was prose plus
//! per-lane hand-rolled loadavg checks, and lanes labeled inconsistently
//! (exp16 used `contended-box/clean-gpu` from vdd_gpu watts; kv-measurements
//! cited mid-burst 1-min loadavg cells; the arena keeps its own contention
//! protocol). This module makes the label one primitive any receipt can
//! cite: [`Tenancy::collect`] samples load, memory, GPU hints, named
//! co-tenant processes, and ollama residency; every missing sensor is a
//! recorded `unknown` with a reason — a receipt, not an error.
//!
//! Nothing here schedules, kills, or loads anything. Samplers only read
//! `/proc`, `/sys`, and pre-existing binaries (never started if absent), and
//! every binary call runs under a hard timeout.

/// The tenancy label for a measurement window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TenancyLabel {
    /// Every readable signal says the box is quiet enough to measure on.
    Clean,
    /// At least one readable signal crossed its threshold (see `reasons`).
    Contended,
    /// Too little was readable to judge — the honest default.
    Unknown,
}

impl TenancyLabel {
    /// Stable lowercase spelling used in JSON and exit codes.
    pub fn as_str(self) -> &'static str {
        match self {
            TenancyLabel::Clean => "clean",
            TenancyLabel::Contended => "contended",
            TenancyLabel::Unknown => "unknown",
        }
    }

    /// CLI exit code for script gating: clean 0, contended 10, unknown 20.
    pub fn exit_code(self) -> u8 {
        match self {
            TenancyLabel::Clean => 0,
            TenancyLabel::Contended => 10,
            TenancyLabel::Unknown => 20,
        }
    }
}

/// Per-dimension verdict inside a sample set (exp16 wanted
/// `contended-box/clean-gpu`; these per-dimension verdicts are that shape).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Readable and under threshold.
    Ok,
    /// Readable and over the CPU-load threshold.
    Over,
    /// Readable and under the memory floor.
    Pressure,
    /// Readable and busy (GPU).
    Busy,
    /// Readable: named co-tenant process(es) present.
    Present,
    /// Readable: model(s) resident in ollama.
    Resident,
    /// Readable: nothing matched (co-tenants / ollama).
    None,
    /// Sensor unreadable — see the sample's `reason`.
    Unknown,
}

impl Verdict {
    /// Stable lowercase spelling used in JSON.
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Ok => "ok",
            Verdict::Over => "over",
            Verdict::Pressure => "pressure",
            Verdict::Busy => "busy",
            Verdict::Present => "present",
            Verdict::Resident => "resident",
            Verdict::None => "none",
            Verdict::Unknown => "unknown",
        }
    }
}

/// Classifier thresholds. Defaults are the fleet's hygiene bar (QB4
/// modular-harmony §3 Rank 3); lanes with a different bar override fields.
#[derive(Clone, Debug)]
pub struct TenancyConfig {
    /// `/proc/loadavg` 1-min value over `nproc` above this ⇒ load over.
    /// Default 0.5 (fleet default; exp16-style bursts).
    pub load_ratio: f64,
    /// MemAvailable below this many KiB ⇒ memory pressure. Default 16 GiB.
    pub mem_available_min_kib: u64,
    /// GPU utilization percent above this ⇒ gpu busy (nvidia-smi hint).
    pub gpu_util_busy_pct: f64,
    /// vdd_gpu-class rail watts above this ⇒ gpu busy, used ONLY when
    /// utilization is unreadable. Conservative default: Thor idles its
    /// VDD_GPU rail around 20–24 W and measured ~21 W mean mid-bench, so
    /// watts only flag the extreme — prefer nvidia-smi when present.
    pub gpu_rail_busy_w: f64,
    /// Co-tenant process names to look for in /proc (comm exact, or cmdline
    /// substring). QB4's named list: thor_math, llama-server, ComfyUI.
    pub cotenant_processes: Vec<String>,
    /// Whether mere presence of a named co-tenant ⇒ Contended. Default true
    /// (a resident llama-server holding the GPU contends a GPU burst even at
    /// idle utilization). Lanes measuring only CPU work may set false.
    pub cotenant_contends: bool,
    /// Whether ollama reporting resident models ⇒ gpu busy. Default true.
    pub ollama_resident_contends: bool,
    /// Hard timeout for the `nvidia-smi` probe.
    pub nvidia_smi_timeout_ms: u64,
    /// Hard timeout for the `ollama ps` probe.
    pub ollama_timeout_ms: u64,
}

impl Default for TenancyConfig {
    fn default() -> Self {
        TenancyConfig {
            load_ratio: 0.5,
            mem_available_min_kib: 16 * 1024 * 1024,
            gpu_util_busy_pct: 20.0,
            gpu_rail_busy_w: 75.0,
            cotenant_processes: vec!["thor_math".into(), "llama-server".into(), "ComfyUI".into()],
            cotenant_contends: true,
            ollama_resident_contends: true,
            nvidia_smi_timeout_ms: 2000,
            ollama_timeout_ms: 3000,
        }
    }
}

/// `/proc/loadavg` + core count sample.
#[derive(Clone, Debug)]
pub struct LoadSample {
    /// Sensor readable.
    pub ok: bool,
    /// Why unreadable (`ok == false`) — a receipt, not an error.
    pub reason: Option<String>,
    /// Verdict once classified.
    pub verdict: Verdict,
    /// 1/5/15-min load averages.
    pub load: Option<(f64, f64, f64)>,
    /// Core count used for normalization (`available_parallelism`).
    pub nproc: Option<usize>,
}

/// `/proc/meminfo` MemAvailable sample.
#[derive(Clone, Debug)]
pub struct MemSample {
    /// Sensor readable.
    pub ok: bool,
    /// Why unreadable.
    pub reason: Option<String>,
    /// Verdict once classified.
    pub verdict: Verdict,
    /// MemAvailable KiB.
    pub mem_available_kib: Option<u64>,
}

/// GPU-side hint sample: nvidia-smi utilization and/or hwmon rail watts.
#[derive(Clone, Debug)]
pub struct GpuSample {
    /// At least one GPU hint readable.
    pub ok: bool,
    /// Why unreadable.
    pub reason: Option<String>,
    /// Verdict once classified.
    pub verdict: Verdict,
    /// nvidia-smi utilization.gpu percent, when the binary exists and answered.
    pub util_pct: Option<f64>,
    /// vdd_gpu-class rail watts from hwmon, when readable.
    pub rail_w: Option<f64>,
    /// Which hint drove the verdict: `nvidia-smi`, `rail`, `ollama`, or `mixed`.
    pub source: Option<&'static str>,
}

/// Named co-tenant process scan of /proc.
#[derive(Clone, Debug)]
pub struct CotenantSample {
    /// /proc was scannable.
    pub ok: bool,
    /// Why unreadable.
    pub reason: Option<String>,
    /// Verdict once classified.
    pub verdict: Verdict,
    /// Matches as `name@pid`.
    pub matches: Vec<String>,
    /// Numeric /proc dirs examined (honesty: how wide the scan was).
    pub scanned_pids: usize,
}

/// `ollama ps` residency probe (binary must already exist; never started).
#[derive(Clone, Debug)]
pub struct OllamaSample {
    /// Probe readable.
    pub ok: bool,
    /// Why unreadable (binary absent, timeout, error exit…).
    pub reason: Option<String>,
    /// Verdict once classified.
    pub verdict: Verdict,
    /// Resident model names.
    pub resident: Vec<String>,
}

/// Raw sample set, before classification. Public so tests and harnesses can
/// classify synthetic sample sets without touching a real box.
#[derive(Clone, Debug)]
pub struct TenancySamples {
    /// Load sample.
    pub load: LoadSample,
    /// Memory sample.
    pub memory: MemSample,
    /// GPU hints.
    pub gpu: GpuSample,
    /// Co-tenant scan.
    pub cotenants: CotenantSample,
    /// Ollama residency.
    pub ollama: OllamaSample,
}

/// A classified tenancy receipt: label + per-dimension samples + reasons.
#[derive(Clone, Debug)]
pub struct Tenancy {
    /// The headline label: clean / contended / unknown.
    pub label: TenancyLabel,
    /// Why it is contended (one per triggered dimension); empty otherwise.
    pub reasons: Vec<String>,
    /// Load sample with verdict.
    pub load: LoadSample,
    /// Memory sample with verdict.
    pub memory: MemSample,
    /// GPU hints with verdict.
    pub gpu: GpuSample,
    /// Co-tenant scan with verdict.
    pub cotenants: CotenantSample,
    /// Ollama residency with verdict.
    pub ollama: OllamaSample,
    /// Hostname when `/proc/sys/kernel/hostname` was readable.
    pub hostname: Option<String>,
    /// Wall time of collection (unix seconds, f64) — the `sampled_at`.
    pub unix_ts: f64,
    /// Thresholds actually used (echoed into the JSON as `thresholds_used`).
    pub config: TenancyConfig,
}

impl Tenancy {
    /// Classify a raw sample set against a config. Pure: no I/O, KAT target.
    ///
    /// Rules (defaults): load1 > nproc × `load_ratio` ⇒ load over; MemAvailable
    /// < `mem_available_min_kib` ⇒ memory pressure; gpu util > `gpu_util_busy_pct`
    /// (else rail W > `gpu_rail_busy_w` when util unreadable) or ollama resident
    /// ⇒ gpu busy; named co-tenant present (when `cotenant_contends`) ⇒ present.
    /// Any triggered reason ⇒ Contended. Otherwise Clean if load OR memory was
    /// readable (the law's core signals); Unknown otherwise — a GPU-only view
    /// cannot honestly certify a quiet box.
    pub fn classify(samples: TenancySamples, config: &TenancyConfig) -> Tenancy {
        let mut s = samples;
        let mut reasons: Vec<String> = Vec::new();
        s.load.verdict = Verdict::Unknown;
        s.memory.verdict = Verdict::Unknown;
        s.gpu.verdict = Verdict::Unknown;
        s.cotenants.verdict = Verdict::Unknown;
        s.ollama.verdict = Verdict::Unknown;

        if let (Some((l1, _, _)), Some(nproc)) = (s.load.load, s.load.nproc) {
            if nproc > 0 && l1 > nproc as f64 * config.load_ratio {
                s.load.verdict = Verdict::Over;
                reasons.push(format!(
                    "load {l1:.2}/{nproc} cores over ratio {:.3}",
                    config.load_ratio
                ));
            } else {
                s.load.verdict = Verdict::Ok;
            }
        }
        if let Some(av) = s.memory.mem_available_kib {
            if av < config.mem_available_min_kib {
                s.memory.verdict = Verdict::Pressure;
                reasons.push(format!(
                    "mem avail {:.1}G below {:.1}G floor",
                    av as f64 / (1024.0 * 1024.0),
                    config.mem_available_min_kib as f64 / (1024.0 * 1024.0)
                ));
            } else {
                s.memory.verdict = Verdict::Ok;
            }
        }
        let mut gpu_busy_by: Option<&'static str> = None;
        if let Some(u) = s.gpu.util_pct {
            if u > config.gpu_util_busy_pct {
                gpu_busy_by = Some("nvidia-smi");
                reasons.push(format!(
                    "gpu util {u:.1}% over {:.1}%",
                    config.gpu_util_busy_pct
                ));
            }
        } else if let Some(w) = s.gpu.rail_w {
            if w > config.gpu_rail_busy_w {
                gpu_busy_by = Some("rail");
                reasons.push(format!(
                    "gpu rail {w:.1}W over {:.1}W (util unreadable)",
                    config.gpu_rail_busy_w
                ));
            }
        }
        if config.ollama_resident_contends && s.ollama.ok && !s.ollama.resident.is_empty() {
            if s.gpu.source.is_none() {
                gpu_busy_by = gpu_busy_by.or(Some("ollama"));
            }
            s.ollama.verdict = Verdict::Resident;
            reasons.push(format!("ollama resident: {}", s.ollama.resident.join(",")));
        } else if s.ollama.ok {
            s.ollama.verdict = Verdict::None;
        }
        if let Some(src) = gpu_busy_by {
            s.gpu.verdict = Verdict::Busy;
            s.gpu.source = Some(src);
        } else if s.gpu.ok {
            s.gpu.verdict = Verdict::Ok;
            if s.gpu.source.is_none() {
                s.gpu.source = Some(if s.gpu.util_pct.is_some() {
                    "nvidia-smi"
                } else {
                    "rail"
                });
            }
        }
        if s.cotenants.ok {
            if !s.cotenants.matches.is_empty() {
                s.cotenants.verdict = Verdict::Present;
                if config.cotenant_contends {
                    reasons.push(format!(
                        "co-tenants running: {}",
                        s.cotenants.matches.join(",")
                    ));
                }
            } else {
                s.cotenants.verdict = Verdict::None;
            }
        }
        let label = if !reasons.is_empty() {
            TenancyLabel::Contended
        } else if s.load.ok || s.memory.ok {
            TenancyLabel::Clean
        } else {
            TenancyLabel::Unknown
        };
        Tenancy {
            label,
            reasons,
            load: s.load,
            memory: s.memory,
            gpu: s.gpu,
            cotenants: s.cotenants,
            ollama: s.ollama,
            hostname: None,
            unix_ts: 0.0,
            config: config.clone(),
        }
    }

    /// One-line human summary, e.g.
    /// `contended: load 8.1/14 cores over, mem ok, gpu busy, co-tenants: llama-server@42`.
    pub fn explain(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        match (self.load.load, self.load.nproc) {
            (Some((l1, _, _)), Some(n)) => parts.push(format!(
                "load {l1:.1}/{n} cores{}",
                if self.load.verdict == Verdict::Over {
                    " over"
                } else {
                    ""
                }
            )),
            _ => parts.push("load unknown".into()),
        }
        parts.push(match self.memory.verdict {
            Verdict::Pressure => format!(
                "mem pressure {:.1}G",
                self.memory.mem_available_kib.unwrap_or(0) as f64 / (1024.0 * 1024.0)
            ),
            Verdict::Ok => "mem ok".into(),
            _ => "mem unknown".into(),
        });
        parts.push(match self.gpu.verdict {
            Verdict::Busy => format!(
                "gpu busy{}",
                match self.gpu.source {
                    Some(src) => format!(" ({src})"),
                    None => String::new(),
                }
            ),
            Verdict::Ok => "gpu ok".into(),
            _ => "gpu unknown".into(),
        });
        if self.cotenants.verdict == Verdict::Present {
            parts.push(format!("co-tenants: {}", self.cotenants.matches.join(",")));
        }
        format!("{}: {}", self.label.as_str(), parts.join(", "))
    }
}

impl Tenancy {
    /// Stable `box-state-tenancy/v1` JSON (hand-rolled, no serde; schema first
    /// key, like the rest of the crate). Deterministic: fixed field order,
    /// fixed float formats, so a lane can pin a golden string. Designed to be
    /// pasted into a tape cell payload: `tenancy` mirrors `label` (QB4's field
    /// name), every sample carries `ok` + `reason` on degradation, and
    /// `thresholds_used` travels with the verdict.
    pub fn to_json(&self) -> String {
        let mut o = String::from("{\"schema\":\"box-state-tenancy/v1\",\"tenancy\":\"");
        o.push_str(self.label.as_str());
        o.push_str("\",\"label\":\"");
        o.push_str(self.label.as_str());
        o.push_str("\",\"sampler_version\":\"tenancy-sampler/v1\",\"sampled_at\":");
        o.push_str(&format!("{:.3}", self.unix_ts));
        if let Some(h) = &self.hostname {
            o.push_str(&format!(",\"hostname\":{}", crate::jesc(h)));
        }
        o.push_str(",\"reasons\":[");
        for (i, r) in self.reasons.iter().enumerate() {
            if i > 0 {
                o.push(',');
            }
            o.push_str(&crate::jesc(r));
        }
        o.push_str("],\"samples\":{\"loadavg\":{");
        o.push_str(&format!("\"ok\":{}", self.load.ok));
        if let Some(r) = &self.load.reason {
            o.push_str(&format!(",\"reason\":{}", crate::jesc(r)));
        }
        o.push_str(&format!(",\"verdict\":\"{}\"", self.load.verdict.as_str()));
        match self.load.load {
            Some((a, b, c)) => o.push_str(&format!(",\"load\":[{a:.2},{b:.2},{c:.2}]")),
            None => o.push_str(",\"load\":null"),
        }
        o.push_str(&format!(
            ",\"nproc\":{}",
            match self.load.nproc {
                Some(n) => n.to_string(),
                None => "null".into(),
            }
        ));
        o.push_str("},\"memory\":{");
        o.push_str(&format!("\"ok\":{}", self.memory.ok));
        if let Some(r) = &self.memory.reason {
            o.push_str(&format!(",\"reason\":{}", crate::jesc(r)));
        }
        o.push_str(&format!(
            ",\"verdict\":\"{}\"",
            self.memory.verdict.as_str()
        ));
        o.push_str(&format!(
            ",\"mem_available_kib\":{}",
            match self.memory.mem_available_kib {
                Some(k) => k.to_string(),
                None => "null".into(),
            }
        ));
        o.push_str("},\"gpu\":{");
        o.push_str(&format!("\"ok\":{}", self.gpu.ok));
        if let Some(r) = &self.gpu.reason {
            o.push_str(&format!(",\"reason\":{}", crate::jesc(r)));
        }
        o.push_str(&format!(",\"verdict\":\"{}\"", self.gpu.verdict.as_str()));
        for (k, v) in [
            ("util_pct", &self.gpu.util_pct),
            ("rail_w", &self.gpu.rail_w),
        ] {
            o.push_str(&format!(
                ",\"{k}\":{}",
                match v {
                    Some(x) => format!("{x:.1}"),
                    None => "null".into(),
                }
            ));
        }
        o.push_str(&format!(
            ",\"source\":{}",
            match self.gpu.source {
                Some(s) => format!("\"{s}\""),
                None => "null".into(),
            }
        ));
        o.push_str("},\"cotenants\":{");
        o.push_str(&format!("\"ok\":{}", self.cotenants.ok));
        if let Some(r) = &self.cotenants.reason {
            o.push_str(&format!(",\"reason\":{}", crate::jesc(r)));
        }
        o.push_str(&format!(
            ",\"verdict\":\"{}\"",
            self.cotenants.verdict.as_str()
        ));
        o.push_str(",\"matches\":[");
        for (i, m) in self.cotenants.matches.iter().enumerate() {
            if i > 0 {
                o.push(',');
            }
            o.push_str(&crate::jesc(m));
        }
        o.push_str(&format!(
            "],\"scanned_pids\":{}}}",
            self.cotenants.scanned_pids
        ));
        o.push_str(",\"ollama\":{");
        o.push_str(&format!("\"ok\":{}", self.ollama.ok));
        if let Some(r) = &self.ollama.reason {
            o.push_str(&format!(",\"reason\":{}", crate::jesc(r)));
        }
        o.push_str(&format!(
            ",\"verdict\":\"{}\"",
            self.ollama.verdict.as_str()
        ));
        o.push_str(",\"resident\":[");
        for (i, m) in self.ollama.resident.iter().enumerate() {
            if i > 0 {
                o.push(',');
            }
            o.push_str(&crate::jesc(m));
        }
        o.push_str("]}},\"thresholds_used\":{");
        let c = &self.config;
        o.push_str(&format!(
            "\"load_ratio\":{:.3},\"mem_available_min_kib\":{},\"gpu_util_busy_pct\":{:.1},\"gpu_rail_busy_w\":{:.1},",
            c.load_ratio, c.mem_available_min_kib, c.gpu_util_busy_pct, c.gpu_rail_busy_w
        ));
        o.push_str("\"cotenant_processes\":[");
        for (i, p) in c.cotenant_processes.iter().enumerate() {
            if i > 0 {
                o.push(',');
            }
            o.push_str(&crate::jesc(p));
        }
        o.push_str(&format!(
            "],\"cotenant_contends\":{},\"ollama_resident_contends\":{}",
            c.cotenant_contends, c.ollama_resident_contends
        ));
        o.push('}');
        o.push('}');
        o
    }
}

/// Run `prog args…` with a hard wall-clock cap, reading stdout. `None` means
/// “do not conclude anything” with a reason: binary absent, spawn failed,
/// timed out (child killed), or non-zero exit. std-only bounded wait —
/// polls `try_wait` every 20 ms and kills on overrun.
fn capped_run(prog: &str, args: &[&str], timeout_ms: u64) -> Result<String, String> {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let mut child = match Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return Err(format!("{prog} not runnable: {e}")),
    };
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("{prog} timed out after {timeout_ms} ms (killed)"));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{prog} wait failed: {e}"));
            }
        }
    };
    if !status.success() {
        return Err(format!("{prog} exited {status}"));
    }
    let out = child
        .stdout
        .take()
        .map(|mut so| {
            use std::io::Read;
            let mut buf = String::new();
            let _ = so.read_to_string(&mut buf);
            buf
        })
        .unwrap_or_default();
    Ok(out)
}

fn nproc_now() -> Option<usize> {
    std::thread::available_parallelism().ok().map(|n| n.get())
}

fn gpu_util_pct(cfg: &TenancyConfig) -> Result<f64, String> {
    let out = capped_run(
        "nvidia-smi",
        &[
            "--query-gpu=utilization.gpu",
            "--format=csv,noheader,nounits",
        ],
        cfg.nvidia_smi_timeout_ms,
    )?;
    // Thor's driver answers "[N/A]" for some fields; utilization is numeric
    // there, but parse defensively: first line, trim '%', parse f64.
    let first = out.lines().next().ok_or("nvidia-smi: empty output")?;
    let v = first.trim().trim_end_matches('%').trim();
    v.parse::<f64>()
        .map_err(|_| format!("nvidia-smi: unparseable utilization {v:?}"))
}

fn gpu_rail_w() -> Option<f64> {
    // The arena's caps evidence uses /sys/class/hwmon/hwmon6 ina3221
    // in1_label=VDD_GPU; scan_hwmon keys rails by exactly those labels, so no
    // hardcoded hwmonN index is needed — label lookup survives renumbering.
    let rails = crate::scan_hwmon("/sys/class/hwmon");
    let (_k, uw) = rails
        .iter()
        .find(|(k, _)| k.to_uppercase().contains("GPU"))?;
    Some(*uw as f64 / 1e6)
}

fn scan_cotenants(names: &[String]) -> Result<(Vec<String>, usize), String> {
    let dir = match std::fs::read_dir("/proc") {
        Ok(d) => d,
        Err(e) => return Err(format!("/proc unreadable: {e}")),
    };
    let mut matches = Vec::new();
    let mut scanned = 0usize;
    for e in dir.flatten() {
        let pid = e.file_name().to_string_lossy().to_string();
        if pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        scanned += 1;
        let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
        let comm = comm.trim();
        for name in names {
            // comm truncates at 15 chars, so long names (ComfyUI under a
            // python wrapper) need the cmdline substring fallback.
            let hit = if comm == name || comm.starts_with(&name[..name.len().min(comm.len())]) {
                comm == name
            } else {
                match std::fs::read_to_string(format!("/proc/{pid}/cmdline")) {
                    Ok(cl) => cl.replace('\0', " ").contains(name.as_str()),
                    Err(_) => false,
                }
            };
            if hit {
                matches.push(format!("{name}@{pid}"));
                break;
            }
        }
    }
    matches.sort();
    Ok((matches, scanned))
}

fn ollama_resident(cfg: &TenancyConfig) -> Result<Vec<String>, String> {
    // Read-only probe, only if the binary is already installed; never starts
    // anything (a stopped server makes `ollama ps` fail fast ⇒ unknown).
    let out = capped_run("ollama", &["ps"], cfg.ollama_timeout_ms)?;
    let mut models = Vec::new();
    for line in out.lines().skip(1) {
        if let Some(m) = line.split_whitespace().next() {
            models.push(m.to_string());
        }
    }
    Ok(models)
}

impl Tenancy {
    /// Sample this box (all sources optional) and classify against `config`.
    /// Every sampler degrades to Unknown with a reason — missing sensors are
    /// receipts, never errors. Never starts a process; binary probes are
    /// capped by `nvidia_smi_timeout_ms` / `ollama_timeout_ms`.
    pub fn collect(config: &TenancyConfig) -> Tenancy {
        let unix_ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        let load_vals = match std::fs::read_to_string("/proc/loadavg") {
            Ok(s) => match crate::parse_loadavg(&s) {
                Some(l) => (Some(l), None),
                None => (None, Some("/proc/loadavg unparseable".to_string())),
            },
            Err(e) => (None, Some(format!("/proc/loadavg unreadable: {e}"))),
        };
        let nproc = nproc_now();
        let load = match (&load_vals.0, &nproc) {
            (Some(_), Some(_)) => LoadSample {
                ok: true,
                reason: None,
                verdict: Verdict::Unknown,
                load: load_vals.0,
                nproc,
            },
            (Some(_), None) => LoadSample {
                ok: false,
                reason: Some("available_parallelism failed".to_string()),
                verdict: Verdict::Unknown,
                load: load_vals.0,
                nproc,
            },
            (None, _) => LoadSample {
                ok: false,
                reason: Some(load_vals.1.unwrap_or_else(|| "loadavg missing".to_string())),
                verdict: Verdict::Unknown,
                load: None,
                nproc,
            },
        };
        let (mem, mem_reason) = match std::fs::read_to_string("/proc/meminfo") {
            Ok(s) => {
                let m = crate::parse_meminfo(&s);
                (m.get("MemAvailable").copied(), None)
            }
            Err(e) => (None, Some(format!("/proc/meminfo unreadable: {e}"))),
        };
        let mem = match (mem, mem_reason) {
            (Some(k), _) => MemSample {
                ok: true,
                reason: None,
                verdict: Verdict::Unknown,
                mem_available_kib: Some(k),
            },
            (None, Some(r)) => MemSample {
                ok: false,
                reason: Some(if r.is_empty() {
                    "MemAvailable key missing from /proc/meminfo".to_string()
                } else {
                    r
                }),
                verdict: Verdict::Unknown,
                mem_available_kib: None,
            },
            (None, None) => MemSample {
                ok: false,
                reason: Some("MemAvailable key missing from /proc/meminfo".to_string()),
                verdict: Verdict::Unknown,
                mem_available_kib: None,
            },
        };
        let util = gpu_util_pct(config);
        let rail = gpu_rail_w();
        let gpu = match (util, rail) {
            (Ok(u), r) => GpuSample {
                ok: true,
                reason: None,
                verdict: Verdict::Unknown,
                util_pct: Some(u),
                rail_w: r,
                source: Some("nvidia-smi"),
            },
            (Err(e), Some(w)) => GpuSample {
                ok: true,
                reason: Some(format!("nvidia-smi hint lost, rail only: {e}")),
                verdict: Verdict::Unknown,
                util_pct: None,
                rail_w: Some(w),
                source: Some("rail"),
            },
            (Err(e), None) => GpuSample {
                ok: false,
                reason: Some(format!("{e}; no GPU-class hwmon rail readable")),
                verdict: Verdict::Unknown,
                util_pct: None,
                rail_w: None,
                source: None,
            },
        };
        let cotenants = match scan_cotenants(&config.cotenant_processes) {
            Ok((matches, scanned_pids)) => CotenantSample {
                ok: true,
                reason: None,
                verdict: Verdict::Unknown,
                matches,
                scanned_pids,
            },
            Err(r) => CotenantSample {
                ok: false,
                reason: Some(r),
                verdict: Verdict::Unknown,
                matches: Vec::new(),
                scanned_pids: 0,
            },
        };
        let ollama = match ollama_resident(config) {
            Ok(resident) => OllamaSample {
                ok: true,
                reason: None,
                verdict: Verdict::Unknown,
                resident,
            },
            Err(r) => OllamaSample {
                ok: false,
                reason: Some(r),
                verdict: Verdict::Unknown,
                resident: Vec::new(),
            },
        };
        let hostname = std::fs::read_to_string("/proc/sys/kernel/hostname")
            .map(|s| s.trim().to_string())
            .ok()
            .filter(|s| !s.is_empty());
        let mut t = Tenancy::classify(
            TenancySamples {
                load,
                memory: mem,
                gpu,
                cotenants,
                ollama,
            },
            config,
        );
        t.hostname = hostname;
        t.unix_ts = unix_ts;
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Synthetic all-clean sample set: 2/14 cores, 48G avail, gpu 3%, no
    /// co-tenants, ollama installed with nothing resident.
    fn clean_samples() -> TenancySamples {
        TenancySamples {
            load: LoadSample {
                ok: true,
                reason: None,
                verdict: Verdict::Unknown,
                load: Some((2.0, 2.0, 2.0)),
                nproc: Some(14),
            },
            memory: MemSample {
                ok: true,
                reason: None,
                verdict: Verdict::Unknown,
                mem_available_kib: Some(48 * 1024 * 1024),
            },
            gpu: GpuSample {
                ok: true,
                reason: None,
                verdict: Verdict::Unknown,
                util_pct: Some(3.0),
                rail_w: Some(21.0),
                source: Some("nvidia-smi"),
            },
            cotenants: CotenantSample {
                ok: true,
                reason: None,
                verdict: Verdict::Unknown,
                matches: vec![],
                scanned_pids: 120,
            },
            ollama: OllamaSample {
                ok: true,
                reason: None,
                verdict: Verdict::Unknown,
                resident: vec![],
            },
        }
    }

    fn unknown_all() -> TenancySamples {
        TenancySamples {
            load: LoadSample {
                ok: false,
                reason: Some("/proc unreadable".into()),
                verdict: Verdict::Unknown,
                load: None,
                nproc: None,
            },
            memory: MemSample {
                ok: false,
                reason: Some("/proc unreadable".into()),
                verdict: Verdict::Unknown,
                mem_available_kib: None,
            },
            gpu: GpuSample {
                ok: false,
                reason: Some("no gpu hints".into()),
                verdict: Verdict::Unknown,
                util_pct: None,
                rail_w: None,
                source: None,
            },
            cotenants: CotenantSample {
                ok: false,
                reason: Some("/proc unreadable".into()),
                verdict: Verdict::Unknown,
                matches: vec![],
                scanned_pids: 0,
            },
            ollama: OllamaSample {
                ok: false,
                reason: Some("binary absent".into()),
                verdict: Verdict::Unknown,
                resident: vec![],
            },
        }
    }

    #[test]
    fn kat_clean() {
        let t = Tenancy::classify(clean_samples(), &TenancyConfig::default());
        assert_eq!(t.label, TenancyLabel::Clean);
        assert!(t.reasons.is_empty());
        assert_eq!(t.load.verdict, Verdict::Ok);
        assert_eq!(t.memory.verdict, Verdict::Ok);
        assert_eq!(t.gpu.verdict, Verdict::Ok);
        assert_eq!(t.gpu.source, Some("nvidia-smi"));
        assert_eq!(t.cotenants.verdict, Verdict::None);
        assert_eq!(t.ollama.verdict, Verdict::None);
        assert_eq!(t.explain(), "clean: load 2.0/14 cores, mem ok, gpu ok");
    }

    #[test]
    fn kat_load_boundary_is_strict() {
        // exactly nproc * ratio is NOT over (strict >); a hair over is.
        let mut s = clean_samples();
        s.load.load = Some((7.0, 7.0, 7.0)); // 14 * 0.5 = 7.0 exactly
        let t = Tenancy::classify(s.clone(), &TenancyConfig::default());
        assert_eq!(t.label, TenancyLabel::Clean, "{:?}", t.reasons);
        s.load.load = Some((7.01, 7.0, 7.0));
        let t = Tenancy::classify(s, &TenancyConfig::default());
        assert_eq!(t.label, TenancyLabel::Contended);
        assert_eq!(t.load.verdict, Verdict::Over);
        assert_eq!(t.reasons[0], "load 7.01/14 cores over ratio 0.500");
    }

    #[test]
    fn kat_mem_boundary_is_strict() {
        let mut s = clean_samples();
        s.memory.mem_available_kib = Some(16 * 1024 * 1024); // exactly the floor: ok
        let t = Tenancy::classify(s.clone(), &TenancyConfig::default());
        assert_eq!(t.label, TenancyLabel::Clean);
        s.memory.mem_available_kib = Some(16 * 1024 * 1024 - 1);
        let t = Tenancy::classify(s, &TenancyConfig::default());
        assert_eq!(t.label, TenancyLabel::Contended);
        assert_eq!(t.memory.verdict, Verdict::Pressure);
        assert_eq!(t.reasons[0], "mem avail 16.0G below 16.0G floor");
    }

    #[test]
    fn kat_gpu_util_and_rail_fallback() {
        // util exactly at threshold: not busy; above: busy via nvidia-smi.
        let mut s = clean_samples();
        s.gpu.util_pct = Some(20.0);
        assert_eq!(
            Tenancy::classify(s.clone(), &TenancyConfig::default()).label,
            TenancyLabel::Clean
        );
        s.gpu.util_pct = Some(97.0);
        let t = Tenancy::classify(s, &TenancyConfig::default());
        assert_eq!(t.label, TenancyLabel::Contended);
        assert_eq!(t.gpu.verdict, Verdict::Busy);
        assert_eq!(t.gpu.source, Some("nvidia-smi"));
        // util unreadable → rail drives the verdict (exp16's signal shape)
        let mut s = clean_samples();
        s.gpu.util_pct = None;
        s.gpu.source = Some("rail");
        s.gpu.reason = Some("nvidia-smi absent".into());
        s.gpu.rail_w = Some(75.0); // exactly at rail floor: ok
        assert_eq!(
            Tenancy::classify(s.clone(), &TenancyConfig::default()).label,
            TenancyLabel::Clean
        );
        s.gpu.rail_w = Some(120.0);
        let t = Tenancy::classify(s, &TenancyConfig::default());
        assert_eq!(t.label, TenancyLabel::Contended);
        assert_eq!(t.gpu.verdict, Verdict::Busy);
        assert_eq!(t.gpu.source, Some("rail"));
    }

    #[test]
    fn kat_cotenants_and_ollama() {
        let mut s = clean_samples();
        s.cotenants.matches = vec!["llama-server@4242".into()];
        let t = Tenancy::classify(s.clone(), &TenancyConfig::default());
        assert_eq!(t.label, TenancyLabel::Contended);
        assert_eq!(t.cotenants.verdict, Verdict::Present);
        assert!(t.reasons[0].starts_with("co-tenants running: llama-server@4242"));
        // a CPU-only lane can unarm cotenant contention: label clean again,
        // but the presence verdict stays honest.
        let cfg = TenancyConfig {
            cotenant_contends: false,
            ..TenancyConfig::default()
        };
        let t = Tenancy::classify(s, &cfg);
        assert_eq!(t.label, TenancyLabel::Clean);
        assert_eq!(t.cotenants.verdict, Verdict::Present);
        // ollama resident models contend the GPU
        let mut s = clean_samples();
        s.ollama.resident = vec!["qwen3:30b".into()];
        let t = Tenancy::classify(s.clone(), &TenancyConfig::default());
        assert_eq!(t.label, TenancyLabel::Contended);
        assert_eq!(t.ollama.verdict, Verdict::Resident);
        assert_eq!(t.reasons[0], "ollama resident: qwen3:30b");
        let cfg = TenancyConfig {
            ollama_resident_contends: false,
            ..TenancyConfig::default()
        };
        assert_eq!(Tenancy::classify(s, &cfg).label, TenancyLabel::Clean);
    }

    #[test]
    fn kat_every_unknown_path_is_a_receipt() {
        let t = Tenancy::classify(unknown_all(), &TenancyConfig::default());
        assert_eq!(t.label, TenancyLabel::Unknown);
        assert!(t.reasons.is_empty());
        assert_eq!(t.load.verdict, Verdict::Unknown);
        assert_eq!(t.memory.verdict, Verdict::Unknown);
        assert_eq!(t.gpu.verdict, Verdict::Unknown);
        assert_eq!(t.cotenants.verdict, Verdict::Unknown);
        assert_eq!(t.ollama.verdict, Verdict::Unknown);
        // reasons are preserved per sample
        assert_eq!(t.gpu.reason.as_deref(), Some("no gpu hints"));
        assert_eq!(
            t.explain(),
            "unknown: load unknown, mem unknown, gpu unknown"
        );
        // a GPU-only view cannot certify a quiet box: still Unknown
        let mut s = unknown_all();
        s.gpu.ok = true;
        s.gpu.util_pct = Some(0.0);
        s.gpu.reason = None;
        let t = Tenancy::classify(s, &TenancyConfig::default());
        assert_eq!(t.label, TenancyLabel::Unknown);
        // but load alone (memory gone) is enough to certify Clean
        let mut s = unknown_all();
        s.load.ok = true;
        let t = Tenancy::classify(s, &TenancyConfig::default());
        assert_eq!(t.label, TenancyLabel::Clean);
    }

    #[test]
    fn kat_threshold_overrides_move_the_bar() {
        // lanes have different hygiene bars: 7.0/14 is clean at 0.5, contended
        // at 0.4; 19 GiB avail clears the 16 GiB default but not a 20 GiB bar;
        // util 40% is quiet for a lane that only cares past 50%.
        let mut s = clean_samples();
        s.load.load = Some((7.0, 7.0, 7.0));
        s.memory.mem_available_kib = Some(19 * 1024 * 1024);
        s.gpu.util_pct = Some(40.0);
        let cfg = TenancyConfig {
            gpu_util_busy_pct: 50.0,
            ..TenancyConfig::default()
        };
        assert_eq!(
            Tenancy::classify(s.clone(), &cfg).label,
            TenancyLabel::Clean
        );
        let cfg = TenancyConfig {
            load_ratio: 0.4,
            gpu_util_busy_pct: 50.0,
            ..TenancyConfig::default()
        };
        let t = Tenancy::classify(s.clone(), &cfg);
        assert_eq!(t.label, TenancyLabel::Contended);
        assert_eq!(t.load.verdict, Verdict::Over);
        let cfg = TenancyConfig {
            mem_available_min_kib: 20 * 1024 * 1024,
            gpu_util_busy_pct: 50.0,
            ..TenancyConfig::default()
        };
        let t = Tenancy::classify(s, &cfg);
        assert_eq!(t.label, TenancyLabel::Contended);
        assert_eq!(t.memory.verdict, Verdict::Pressure);
        assert_eq!(t.gpu.verdict, Verdict::Ok, "40% < overridden 50% bar");
    }

    #[test]
    fn kat_defaults_pinned() {
        // Fleet hygiene bar pinned (QB4 §3 Rank 3): changing any default is a
        // breaking hygiene change, not a refactor — this KAT exists to make
        // that loud.
        let c = TenancyConfig::default();
        assert_eq!(c.load_ratio, 0.5);
        assert_eq!(c.mem_available_min_kib, 16 * 1024 * 1024);
        assert_eq!(c.gpu_util_busy_pct, 20.0);
        assert_eq!(c.gpu_rail_busy_w, 75.0);
        assert_eq!(
            c.cotenant_processes,
            vec!["thor_math", "llama-server", "ComfyUI"]
        );
        assert!(c.cotenant_contends);
        assert!(c.ollama_resident_contends);
        assert_eq!(c.nvidia_smi_timeout_ms, 2000);
        assert_eq!(c.ollama_timeout_ms, 3000);
        assert_eq!(TenancyLabel::Clean.exit_code(), 0);
        assert_eq!(TenancyLabel::Contended.exit_code(), 10);
        assert_eq!(TenancyLabel::Unknown.exit_code(), 20);
    }

    #[test]
    fn json_shape_golden() {
        // box-state-tenancy/v1, pinned byte-for-byte: schema first, tenancy
        // mirrors label, fixed order/formats — lanes may pin this string.
        let mut t = Tenancy::classify(clean_samples(), &TenancyConfig::default());
        t.hostname = Some("thor".into());
        t.unix_ts = 1798684059.642;
        let j = t.to_json();
        assert_eq!(
            j,
            r#"{"schema":"box-state-tenancy/v1","tenancy":"clean","label":"clean","sampler_version":"tenancy-sampler/v1","sampled_at":1798684059.642,"hostname":"thor","reasons":[],"samples":{"loadavg":{"ok":true,"verdict":"ok","load":[2.00,2.00,2.00],"nproc":14},"memory":{"ok":true,"verdict":"ok","mem_available_kib":50331648},"gpu":{"ok":true,"verdict":"ok","util_pct":3.0,"rail_w":21.0,"source":"nvidia-smi"},"cotenants":{"ok":true,"verdict":"none","matches":[],"scanned_pids":120},"ollama":{"ok":true,"verdict":"none","resident":[]}},"thresholds_used":{"load_ratio":0.500,"mem_available_min_kib":16777216,"gpu_util_busy_pct":20.0,"gpu_rail_busy_w":75.0,"cotenant_processes":["thor_math","llama-server","ComfyUI"],"cotenant_contends":true,"ollama_resident_contends":true}}"#
        );
    }

    #[test]
    fn json_degraded_golden() {
        // Everything missing: still valid JSON, every sample carries its
        // reason, hostname omitted, label unknown. (exp16-style receipts on
        // boxes without the sensors must look like this, not error out.)
        let mut t = Tenancy::classify(unknown_all(), &TenancyConfig::default());
        t.unix_ts = 0.0;
        let j = t.to_json();
        assert!(j.starts_with("{\"schema\":\"box-state-tenancy/v1\",\"tenancy\":\"unknown\",\"label\":\"unknown\""), "{j}");
        assert!(j.contains("\"loadavg\":{\"ok\":false,\"reason\":\"/proc unreadable\",\"verdict\":\"unknown\",\"load\":null,\"nproc\":null}"), "{j}");
        assert!(j.contains("\"gpu\":{\"ok\":false,\"reason\":\"no gpu hints\",\"verdict\":\"unknown\",\"util_pct\":null,\"rail_w\":null,\"source\":null}"), "{j}");
        assert!(j.contains("\"ollama\":{\"ok\":false,\"reason\":\"binary absent\",\"verdict\":\"unknown\",\"resident\":[]}"), "{j}");
        assert!(!j.contains("hostname"), "{j}");
    }

    #[test]
    fn json_contended_carries_reasons() {
        let mut s = clean_samples();
        s.load.load = Some((8.1, 7.0, 6.0));
        s.gpu.util_pct = Some(97.0);
        let t = Tenancy::classify(s, &TenancyConfig::default());
        assert_eq!(t.label, TenancyLabel::Contended);
        let j = t.to_json();
        assert!(j.contains("\"tenancy\":\"contended\""), "{j}");
        assert!(j.contains("\"reasons\":[\"load 8.10/14 cores over ratio 0.500\",\"gpu util 97.0% over 20.0%\"]"), "{j}");
        assert_eq!(
            t.explain(),
            "contended: load 8.1/14 cores over, mem ok, gpu busy (nvidia-smi)"
        );
    }

    #[test]
    fn collect_smoke_live_box() {
        // On any Linux box with /proc, collect must yield a usable receipt;
        // probes stay short so tests never hang on a sick sensor.
        let cfg = TenancyConfig {
            nvidia_smi_timeout_ms: 700,
            ollama_timeout_ms: 700,
            ..TenancyConfig::default()
        };
        let t = Tenancy::collect(&cfg);
        assert!(
            matches!(t.label, TenancyLabel::Clean | TenancyLabel::Contended),
            "{:?} {:?}",
            t.label,
            t.reasons
        );
        assert!(t.load.ok || t.load.reason.is_some());
        assert!(t.memory.ok || t.memory.reason.is_some());
        let j = t.to_json();
        assert!(j.starts_with("{\"schema\":\"box-state-tenancy/v1\""), "{j}");
        assert!(j.ends_with("\"ollama_resident_contends\":true}}"), "{j}");
        assert!(!t.explain().is_empty());
        assert!(
            t.unix_ts > 1_600_000_000.0,
            "sampled_at sane: {}",
            t.unix_ts
        );
    }
}
