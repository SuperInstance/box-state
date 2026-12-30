# Changelog

## 0.1.1 — 2026-12-30

Fixed the `-0.00` watts bug reproduced live on the UNO Q board (quest 400):
boards with thermal-only hwmon expose zero power rails, and an empty-map
`sum::<f64>()` is `-0.0` in IEEE-754 (`Sum` seeds from `-0.0`), so
`mean_total_w` printed as `-0.00`.

- `EnergyReport::mean_total_w` is now canonicalized (`-0.0` → `+0.0`) via a
  private `canonical_mean_w`; regression test asserts the sign bit.
- New honesty field `EnergyReport::rails_detected` and `RESULT rails=N` line:
  when `rails=0`, `mean_total_w` carries no information — check this first.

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
