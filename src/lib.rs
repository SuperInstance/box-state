//! # box-state
//!
//! **The box's state beside every number.** Benchmarks without machine state are
//! anecdotes: a contended 14-core SoC and an idle one differ by 10× on the same
//! kernel. `box-state` samples the things that actually change results — power
//! rails, die temperature (with trip points), device clocks, load, memory
//! pressure — into one-line labels, JSON snapshots, and integrated energy.
//!
//! Built on a Jetson AGX Thor (ina3221 rails via hwmon, devfreq GPU clocks,
//! thermal zones), degrades gracefully anywhere: missing sources become `None`,
//! never errors.
//!
//! ```no_run
//! let s = box_state::Snapshot::collect();
//! println!("{}", s.label());
//! // load=8.1 tj=57.1C gpu=1575MHz vdd_gpu=24.3W avail=48.2G
//! ```
//!
//! Energy around a workload:
//!
//! ```no_run
//! let meter = box_state::EnergyMeter::start(10);
//! // ... run the thing being measured ...
//! let report = meter.stop();
//! println!("{:?} J over {:.2}s ({} samples)", report.joules.get("VDD_GPU"), report.wall_s, report.samples);
//! ```

#![warn(missing_docs)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// One power rail sample: microwatts.
pub type RailUw = i64;

/// A point-in-time machine state.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// 1/5/15-minute load averages (`/proc/loadavg`).
    pub load: Option<(f64, f64, f64)>,
    /// MemTotal / MemAvailable / SwapFree in KiB (`/proc/meminfo`).
    pub mem_total_kib: Option<u64>,
    /// MemAvailable KiB.
    pub mem_available_kib: Option<u64>,
    /// SwapFree KiB.
    pub swap_free_kib: Option<u64>,
    /// Power rails in microwatts, keyed by hwmon label (e.g. `VDD_GPU`).
    pub rails_uw: BTreeMap<String, RailUw>,
    /// Thermal zones: name → (temp_milliC, Option<trip0_milliC>).
    pub thermals_mC: BTreeMap<String, (i64, Option<i64>)>,
    /// Devfreq devices: name → `cur_freq` in the unit the device reports
    /// (documented kHz; some devices — e.g. Thor — report Hz; [`Snapshot::label`]
    /// normalizes by magnitude, JSON keeps raw).
    pub freqs_khz: BTreeMap<String, u64>,
    /// Collection instant (monotonic, for deltas).
    pub at: Instant,
    /// Wall time of collection (unix seconds, f64).
    pub unix_ts: f64,
}

impl Default for Snapshot {
    fn default() -> Self {
        Snapshot {
            load: None,
            mem_total_kib: None,
            mem_available_kib: None,
            swap_free_kib: None,
            rails_uw: BTreeMap::new(),
            thermals_mC: BTreeMap::new(),
            freqs_khz: BTreeMap::new(),
            at: Instant::now(),
            unix_ts: 0.0,
        }
    }
}

impl Snapshot {
    /// Sample everything available on this machine.
    pub fn collect() -> Snapshot {
        let mut s = Snapshot {
            at: Instant::now(),
            unix_ts: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0),
            ..Default::default()
        };
        s.load = read_loadavg_fs("/proc/loadavg").ok();
        if let Ok(mi) = std::fs::read_to_string("/proc/meminfo") {
            let m = parse_meminfo(&mi);
            s.mem_total_kib = m.get("MemTotal").copied();
            s.mem_available_kib = m.get("MemAvailable").copied();
            s.swap_free_kib = m.get("SwapFree").copied();
        }
        s.rails_uw = scan_hwmon("/sys/class/hwmon");
        s.thermals_mC = scan_thermals("/sys/class/thermal");
        s.freqs_khz = scan_devfreq("/sys/class/devfreq");
        s
    }

    /// The one-line honest label: load, hottest die temp, primary clock,
    /// primary rail power, available memory. Missing sources drop out.
    pub fn label(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some((l1, _, _)) = self.load {
            parts.push(format!("load={l1:.1}"));
        }
        if let Some((name, (mc, _))) = hottest(&self.thermals_mC) {
            parts.push(format!("{}={:.1}C", short_zone(name), *mc as f64 / 1000.0));
        }
        for (k, v) in &self.freqs_khz {
            if k.contains("gpc") || self.freqs_khz.len() == 1 {
                // devfreq cur_freq is documented kHz, but some devices (Thor) report Hz;
                // normalize by magnitude: >1e8 must be Hz
                let khz = if *v > 100_000_000 { *v / 1000 } else { *v };
                parts.push(format!("{}={}MHz", short_zone(k), khz / 1000));
                break;
            }
        }
        for (k, v) in &self.rails_uw {
            if k.to_uppercase().contains("GPU") || self.rails_uw.len() == 1 {
                parts.push(format!("{}={:.1}W", k.to_lowercase(), *v as f64 / 1e6));
                break;
            }
        }
        if let Some(av) = self.mem_available_kib {
            parts.push(format!("avail={:.1}G", av as f64 / (1024.0 * 1024.0)));
        }
        if parts.is_empty() {
            "box-state: no sources".to_string()
        } else {
            parts.join(" ")
        }
    }

    /// Stable JSON rendering (hand-rolled; no serde).
    pub fn to_json(&self) -> String {
        let mut o = String::from("{\"schema\":\"box-state/v1\",\"unix_ts\":");
        o.push_str(&format!("{:.3}", self.unix_ts));
        if let Some((a, b, c)) = self.load {
            o.push_str(&format!(",\"load\":[{a:.2},{b:.2},{c:.2}]"));
        } else {
            o.push_str(",\"load\":null");
        }
        o.push_str(",\"rails_uw\":{");
        for (i, (k, v)) in self.rails_uw.iter().enumerate() {
            if i > 0 { o.push(','); }
            o.push_str(&format!("\"{k}\":{v}"));
        }
        o.push_str("},\"thermals_mC\":{");
        for (i, (k, (t, trip))) in self.thermals_mC.iter().enumerate() {
            if i > 0 { o.push(','); }
            o.push_str(&format!("\"{k}\":{{\"temp\":{t},\"trip\":{}}}",
                match trip { Some(x) => x.to_string(), None => "null".into() }));
        }
        o.push_str("},\"freqs_khz\":{");
        for (i, (k, v)) in self.freqs_khz.iter().enumerate() {
            if i > 0 { o.push(','); }
            o.push_str(&format!("\"{k}\":{v}"));
        }
        o.push('}');
        for (k, v) in [("mem_total_kib", self.mem_total_kib), ("mem_available_kib", self.mem_available_kib), ("swap_free_kib", self.swap_free_kib)] {
            o.push_str(&format!(",\"{k}\":{}", match v { Some(x) => x.to_string(), None => "null".into() }));
        }
        o.push('}');
        o
    }

    /// GiB of MemAvailable (0 when unknown).
    pub fn avail_gib(&self) -> f64 {
        self.mem_available_kib.unwrap_or(0) as f64 / (1024.0 * 1024.0)
    }
}

fn short_zone(s: &str) -> String {
    s.replace("thermal_zone", "tz").replace("-0", "").replace('_', "-")
}
fn hottest(m: &BTreeMap<String, (i64, Option<i64>)>) -> Option<(&String, &(i64, Option<i64>))> {
    m.iter().max_by_key(|(_, (t, _))| *t).map(|(k, v)| (k, v))
}

/// Parse `/proc/loadavg`-style content: three floats then more.
pub fn parse_loadavg(s: &str) -> Option<(f64, f64, f64)> {
    let mut it = s.split_whitespace();
    Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?))
}
fn read_loadavg_fs(p: &str) -> std::io::Result<(f64, f64, f64)> {
    let s = std::fs::read_to_string(p)?;
    parse_loadavg(&s).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "loadavg"))
}

/// Parse `/proc/meminfo`-style content into KiB values.
pub fn parse_meminfo(s: &str) -> BTreeMap<String, u64> {
    let mut m = BTreeMap::new();
    for line in s.lines() {
        if let Some((k, rest)) = line.split_once(':') {
            let v = rest.trim().trim_end_matches("kB").trim();
            if let Ok(n) = v.parse::<u64>() {
                m.insert(k.trim().to_string(), n);
            }
        }
    }
    m
}

/// Compute microwatts from ina3221-style mV and mA readings.
pub fn rail_uw(mv: i64, ma: i64) -> i64 {
    mv * ma // (mV × mA) = µW
}

fn read_i64<P: AsRef<std::path::Path>>(p: P) -> Option<i64> {
    std::fs::read_to_string(p).ok()?.trim().parse().ok()
}

/// Scan `/sys/class/hwmon` for ina3221-style chips: for every inN_input with a
/// matching currN_input, emit a rail keyed by inN_label (or `<chip>_inN`).
pub fn scan_hwmon(root: &str) -> BTreeMap<String, RailUw> {
    let mut rails = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(root) else { return rails };
    for e in entries.flatten() {
        let base = e.path();
        let chip = std::fs::read_to_string(base.join("name")).unwrap_or_default();
        let chip = chip.trim();
        for n in 0..8 {
            let mv = match read_i64(&base.join(format!("in{n}_input"))) { Some(v) => v, None => continue };
            let ma = match read_i64(&base.join(format!("curr{n}_input"))) { Some(v) => v, None => continue };
            let label = std::fs::read_to_string(base.join(format!("in{n}_label")))
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|_| format!("{chip}_in{n}"));
            rails.insert(label, rail_uw(mv, ma));
        }
    }
    rails
}

/// Scan `/sys/class/thermal`: zone name/type → (temp milliC, first trip point).
pub fn scan_thermals(root: &str) -> BTreeMap<String, (i64, Option<i64>)> {
    let mut out = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(root) else { return out };
    for e in entries.flatten() {
        let base = e.path();
        let Some(t) = read_i64(base.join("temp")) else { continue };
        let zname = base.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let ttype = std::fs::read_to_string(base.join("type")).map(|s| s.trim().to_string()).unwrap_or(zname.clone());
        let trip = read_i64(base.join("trip_point_0_temp"));
        let key = if ttype == zname { zname } else { format!("{ttype}({zname})") };
        out.insert(key, (t, trip));
    }
    out
}

/// Scan `/sys/class/devfreq`: device → cur_freq.
pub fn scan_devfreq(root: &str) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(root) else { return out };
    for e in entries.flatten() {
        let base = e.path();
        if let Some(f) = read_i64(base.join("cur_freq")) {
            let name = base.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            out.insert(name, f as u64);
        }
    }
    out
}

/// Integrated energy over a workload: samples rails on a background thread.
pub struct EnergyMeter {
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<BTreeMap<String, f64>>>,
    started: Instant,
}

/// Result of an [`EnergyMeter`] run.
#[derive(Clone, Debug)]
pub struct EnergyReport {
    /// Joules per rail label.
    pub joules: BTreeMap<String, f64>,
    /// Wall seconds of the measured window.
    pub wall_s: f64,
    /// Number of samples taken per rail.
    pub samples: u64,
    /// Mean summed watts across all REPORTED rails — rails can overlap
    /// (e.g. Thor's ina238 appears to measure total feed); use per-rail joules
    /// for attribution. Always canonical `+0.0` when no rails were seen
    /// (never `-0.0`: empty-iterator `sum::<f64>()` starts from `-0.0`).
    pub mean_total_w: f64,
    /// How many power rails were actually detected (0 on boards with
    /// thermal-only hwmon, e.g. the UNO Q: `mean_total_w` is meaningless
    /// there — check this field before trusting watts).
    pub rails_detected: usize,
}

/// Mean watts, canonicalized: an empty rail map sums to `-0.0` in IEEE-754
/// (`Iterator::sum` seeds with `-0.0` via `Sum`), and `-0.0 / wall` stays
/// `-0.0`, which prints as "-0.00". Fold any zero to `+0.0`.
fn canonical_mean_w(total_j: f64, wall_s: f64) -> f64 {
    let m = if wall_s > 0.0 { total_j / wall_s } else { 0.0 };
    if m == 0.0 { 0.0 } else { m }
}

impl EnergyMeter {
    /// Start sampling all rails every `interval_ms` milliseconds.
    pub fn start(interval_ms: u64) -> EnergyMeter {
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let handle = std::thread::spawn(move || {
            let mut acc: BTreeMap<String, f64> = BTreeMap::new(); // µJ
            let mut last = scan_hwmon("/sys/class/hwmon");
            let mut t0 = Instant::now();
            let mut samples = 0u64;
            let iv = Duration::from_millis(interval_ms.max(1));
            while !stop2.load(Ordering::Relaxed) {
                std::thread::sleep(iv);
                let now = scan_hwmon("/sys/class/hwmon");
                let t1 = Instant::now();
                let dt_us = t1.duration_since(t0).as_micros() as f64;
                for (k, v) in &now {
                    let prev = last.get(k).copied().unwrap_or(*v);
                    let mean_uw = (prev + *v) as f64 / 2.0;
                    *acc.entry(k.clone()).or_default() += mean_uw * dt_us; // µW·µs = µJ·1e6? careful: µW × µs = 1e-12 J... see finish conversion
                }
                samples += 1;
                last = now;
                t0 = t1;
            }
            // µW × µs = 1e-6 W × 1e-6 s = 1e-12 J → divide by 1e12 for J; keep µJ scale: /1e6
            let mut out = BTreeMap::new();
            for (k, uj_scaled) in acc {
                out.insert(k, uj_scaled / 1e12); // joules
            }
            out.insert("__samples__".into(), samples as f64);
            out
        });
        EnergyMeter { stop, handle: Some(handle), started: Instant::now() }
    }

    /// Stop sampling and integrate.
    pub fn stop(mut self) -> EnergyReport {
        self.stop.store(true, Ordering::Relaxed);
        let mut joules = self.handle.take().map(|h| h.join().unwrap_or_default()).unwrap_or_default();
        let samples = joules.remove("__samples__").unwrap_or(0.0) as u64;
        let wall_s = self.started.elapsed().as_secs_f64();
        let total_j: f64 = joules.values().sum();
        let rails_detected = joules.len();
        EnergyReport { joules, wall_s, samples, mean_total_w: canonical_mean_w(total_j, wall_s), rails_detected }
    }
}

/// Thermal guard: abort stress work before hitting trip points.
#[derive(Clone, Debug)]
pub struct ThermalGuard {
    /// Absolute ceiling in milliC (used even if trips are unreadable).
    pub max_mC: i64,
    /// Margin below each zone's first trip point, milliC.
    pub trip_margin_mC: i64,
}

impl Default for ThermalGuard {
    fn default() -> Self {
        ThermalGuard { max_mC: 90_000, trip_margin_mC: 10_000 }
    }
}

impl ThermalGuard {
    /// `Ok(())` when every zone is below min(max_mC, trip0 − margin).
    pub fn check(&self, s: &Snapshot) -> std::result::Result<(), String> {
        for (name, (t, trip)) in &s.thermals_mC {
            let ceil = match trip {
                Some(tp) => (*tp - self.trip_margin_mC).min(self.max_mC),
                None => self.max_mC,
            };
            if *t >= ceil {
                return Err(format!("{name} at {:.1}C >= ceiling {:.1}C", *t as f64 / 1000.0, ceil as f64 / 1000.0));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mean_watts_never_negative_zero() {
        // Regression (0.1.1, reproduced live on the UNO Q board): thermal-only
        // hwmon => zero rails => empty-map sum::<f64>() is -0.0 (IEEE-754 Sum
        // seeds from -0.0), and -0.0/wall stays -0.0, printing "-0.00".
        let empty: f64 = BTreeMap::<String, f64>::new().values().sum();
        assert!(empty.is_sign_negative(), "precondition: empty f64 sum is -0.0");
        let m = canonical_mean_w(empty, 3.458);
        assert!(m == 0.0 && m.is_sign_positive(), "-0.0 must canonicalize to +0.0");
        assert_eq!(format!("{m:.2}"), "0.00");
        assert_eq!(canonical_mean_w(0.0, 0.0), 0.0, "zero wall time => +0.0");
        // real means are untouched (Thor VDD_GPU example: 112.7 J / 3.458 s)
        assert!((canonical_mean_w(112.7, 3.458) - 32.59).abs() < 0.01);
    }
    #[test]
    fn parses() {
        assert_eq!(parse_loadavg("4.88 5.02 4.97 3/1234 5678\n"), Some((4.88, 5.02, 4.97)));
        let m = parse_meminfo("MemTotal:       128794144 kB\nMemAvailable: 50331648 kB\nSwapFree:  16777216 kB \n");
        assert_eq!(m["MemTotal"], 128794144);
        assert_eq!(m["MemAvailable"], 50331648);
        assert_eq!(m["SwapFree"], 16777216);
        assert_eq!(rail_uw(15_000, 1_600), 24_000_000); // 24 W
    }
    #[test]
    fn label_and_json() {
        let mut s = Snapshot::default();
        s.load = Some((8.1, 7.0, 6.0));
        s.thermals_mC.insert("tj-thermal".into(), (57_100, Some(80_000)));
        s.freqs_khz.insert("gpu-gpc-0".into(), 1_575_000);
        s.rails_uw.insert("VDD_GPU".into(), 24_300_000);
        s.mem_available_kib = Some(50 * 1024 * 1024);
        let l = s.label();
        assert!(l.contains("load=8.1") && l.contains("57.1C") && l.contains("1575MHz") && l.contains("24.3W") && l.contains("avail=50.0G"), "{l}");
        let j = s.to_json();
        assert!(j.contains("\"schema\":\"box-state/v1\"") && j.contains("\"VDD_GPU\":24300000"));
    }
    #[test]
    fn guard_trips() {
        let mut s = Snapshot::default();
        s.thermals_mC.insert("tj".into(), (75_000, Some(80_000)));
        let g = ThermalGuard::default();
        assert!(g.check(&s).is_err()); // 75 >= 80-10
        s.thermals_mC.insert("tj".into(), (65_000, Some(80_000)));
        assert!(g.check(&s).is_ok());
    }
}
