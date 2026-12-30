# Changelog

## 0.1.0 — 2026-12-30

First release, built and live-validated on Jetson AGX Thor (CUDA 13.5 box, driver 595.113).

- `Snapshot::collect()`: loadavg, meminfo (total/available/swap-free), all hwmon rails with
  voltage×current pairs (label-keyed µW), thermal zones with first trip points, devfreq clocks.
- `label()`: the one-line honest box state; magnitude-based Hz/kHz normalization for devfreq.
- `to_json()`: stable `box-state/v1` schema (hand-rolled, no serde).
- `EnergyMeter`: background trapezoidal µJ integration per rail → `EnergyReport` (joules/rail,
  wall, samples, summed mean watts with overlap caveat).
- `ThermalGuard`: per-zone ceiling = min(max_mC, trip0 − margin); used to gate stress runs.
- CLI: `label`, `json`, `watch N [ms]`, `energy [--interval-ms N] -- CMD...` with grep-friendly
  `RESULT` lines and before/after labels.
- 5 unit tests (parsers, label, guard). Degrades gracefully off-Jetson (all sources optional).
