# Changelog

## 0.3.0 — 2026-12-31

Strictly **additive**: `box-state/v1` JSON, `box-state-energy/v1`, `RESULT`
lines, `label()` output, exit codes, and every 0.2 public API item are
byte/API-identical — pinned by `tests/backcompat.rs` (exact golden strings +
CLI surface + API compile pin). QB4 modular-harmony §3 Rank 3: the fleet's
co-tenancy law (measurement hygiene on a shared box) becomes a primitive
every receipt can cite, instead of prose + per-lane hand-rolled loadavg
checks. What it unblocks: every future lane's measurement receipt ships a
`box-state-tenancy/v1` label (exp16's `contended-box/clean-gpu`,
kv-measurements' mid-burst cells, the arena's void-rep rule all converge on
one instrument).

- **`tenancy` module** — `Tenancy::collect(&TenancyConfig)`: loadavg (1-min
  over nproc), MemAvailable, GPU hints (nvidia-smi util under a hard timeout,
  else vdd_gpu-class hwmon rail watts — the arena's caps path, looked up by
  label so hwmon renumbering can't bite), named co-tenant processes
  (thor_math/llama-server/ComfyUI via /proc), ollama resident models
  (`ollama ps` only if already installed; nothing is ever started). Every
  missing sensor degrades to `unknown` with a reason string — a receipt, not
  an error. `Tenancy::classify` is pure (KAT target).
- **Labels** — clean / contended / unknown (unknown = honest default when
  neither load nor memory is readable); per-dimension verdicts give
  exp16-style `contended-box/clean-gpu` splits without a second label API.
- **Thresholds overridable** — `TenancyConfig` (defaults KAT-pinned: load
  ratio 0.5, mem floor 16 GiB, GPU util 20%, rail 75 W, co-tenants contend);
  CLI flags `--load-ratio` / `--mem-min-gib` / `--gpu-busy-pct` /
  `--no-cotenants` / `--no-ollama`.
- **Receipt JSON** — `box-state-tenancy/v1` (hand-rolled, zero deps, schema
  first; `tenancy` mirrors `label` for QB4's field name; samples carry
  ok/reason; `thresholds_used` travels with the verdict; golden-pinned
  byte-for-byte). `explain()` one-liner.
- **CLI** — `box-state tenancy [--watch N] [--interval-ms MS] …`; exit codes
  0 clean / 10 contended / 20 unknown (worst sample wins over a series).
- **Tests** — 12 new KATs (classifier boundaries, every unknown path,
  overrides, defaults pinned, JSON goldens, live collect smoke), 3 CLI
  exit-code/series tests, 4 backcompat pins; `tests/` dir now in use.
- Housekeeping (behavior-neutral): repo made fmt-clean under rustfmt 1.11
  (0.2.0 sources predate it), 5 clippy lints fixed in pre-existing code
  (identity map, two needless borrows, two `Default`+field-assign test
  patterns), and the 0.1.1 `-0.0` test's std-version-dependent precondition
  replaced with a toolchain-portable output-contract loop (0.2.0 fails the
  same way on 1.74 — verified on the published commit). MSRV 1.74 now
  actually verified: full suite green on `cargo +1.74` and stable 1.100.

## 0.2.0 — 2026-12-30

Grid-PoC P3 friction fixes (fleet-handoff `data/grid-poc-2026-12-30/POC-REPORT.md`,
F1/F4/F6). Additive minor: exit codes (0/1/2/3), the `RESULT` line format, and the
`box-state/v1` schema string are all unchanged.

- **`energy --json` (F1)** — appends a `box-state-energy/v1` JSON report *after* the
  usual `RESULT` lines (which stay byte-compatible for the fleet-cell adapter).
  Schema is the first key; every number carries its unit label (`wall_s`,
  `interval_ms`, `joules`, `mean_total_w`, `rails_detected`); the measured window's
  `before`/`after` states embed as full `box-state/v1` snapshots. Library entry
  point: `EnergyReport::to_json`.
- **`freqs_khz` unit mislabel fixed honestly (F4)** — the field named kHz held Hz
  (gpu-gpc-0 = 1575000000): a 1000× consumer bug bait. **Decision: stay on
  `box-state/v1`** (not a `v2` bump) because the known parsers key off the schema
  string — fleet-cell's sniffer hard-errors on unknown schema tags and gridview.py
  selects measurement rows by `payload_schema == "box-state/v1"`, so a v2 bump
  would break P3 ingest outright. The JSON gains the honest `freqs_hz`;
  `freqs_khz` is kept for **one deprecation cycle**, now truly kHz (Hz ÷ 1000).
  Consumers: fleet-cell records the payload without parsing freqs (unaffected);
  gridview.py compensated for the bug by dividing `freqs_khz` by 1e6 — it must
  switch to `freqs_hz` (same ÷1e6 math, honest field). Rust API: struct field
  renamed `Snapshot::freqs_hz`, values normalized to Hz at scan time via the new
  `normalize_freq_hz` (magnitude rule: >1e8 ⇒ Hz, else kHz×1000 — the same rule
  `label()` always used); `scan_devfreq` now returns normalized Hz.
- **Command round-trip (F6-adjacent)** — the energy JSON records the measured
  command as `command_argv` (JSON array of argv strings; spaces/quotes survive)
  alongside the legacy space-joined `command` string.
- Tests: unit-conversion KAT (known Hz in → both `freqs_hz` and `freqs_khz`
  correct, incl. the magnitude boundary) and energy-JSON shape (schema first key,
  argv escaping, `exit` passthrough incl. `null` on signal kill, embedded
  snapshots).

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
