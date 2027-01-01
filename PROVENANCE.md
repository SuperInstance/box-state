# PROVENANCE

Clean-room Rust, written 2026-12-30 on the Jetson AGX Thor it measures. No third-party code
was read or translated. The design distills two internal fleet harnesses:

1. The energy-sampler pattern (a background thread integrating `in1_input × curr1_input` from
   the hwmon ina3221 at fixed intervals beside every timed GEMM) used in the fleet's October
   cuBLASLt FP4 benchmarks on this machine.
2. The thermal-guard pattern (per-zone ceiling = min(absolute cap, first trip point − margin),
   aborting stress sweeps before trips) used in the fleet's thermal-determinism experiment
   (1 144 GPU runs across 45–73 °C, guard fired 3× at ~70 °C, trips at 80+).

The sysfs interfaces consumed (`/proc/loadavg`, `/proc/meminfo`, `/sys/class/hwmon/*`,
`/sys/class/thermal/*`, `/sys/class/devfreq/*`) are documented Linux kernel ABI.

Device-specific findings recorded in the README caveats (Hz-vs-kHz devfreq on this device;
ina238 rail overlap) were measured live on 2026-12-30 and are the kind of facts this crate
exists to keep beside numbers.

0.3.0's tenancy law codifies the fleet's own documented incidents (exp16's contended-box label from vdd_gpu watts, kv-measurements' mid-burst loadavg cells, the arena's void-rep contention protocol; QB4 modular-harmony report 2026-12-31, §3 Rank 3). The nvidia-smi / ollama probes are read-only and timeout-capped; no external code was read or translated for them either.
