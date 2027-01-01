# box-state

**The box's state beside every number.** A benchmark without machine state is an anecdote:
the same kernel on a contended 14-core SoC and an idle one can differ 10×. `box-state` samples
what actually changes results — **SoC power rails (µW), die temps with trip points, device clocks,
load, memory pressure** — as one-line labels, stable JSON, integrated energy, and thermal guards.

Zero dependencies · std only · `MIT OR Apache-2.0` · built and validated on a **Jetson AGX Thor**
(ina3221 + ina238 rails, 5 thermal zones, devfreq GPU clocks), degrades gracefully anywhere
(missing sources → `None`, never an error).

## Use

```console
$ box-state label
load=7.5 tj-thermal=59.2C gpu-gpc=1575MHz vdd_gpu=23.6W avail=18.9G

$ box-state json | head -c 200
{"schema":"box-state/v1","unix_ts":1798627328.676,"load":[7.46,7.59,7.32],"rails_uw":{"VDD_CPU_SOC_MSS":21639200,"VDD_GPU":23606400,...

$ box-state energy --interval-ms 50 -- ./my_benchmark
RESULT cmd=["./my_benchmark"] exit=Some(0) wall_s=3.008 samples=56
RESULT rail=VDD_GPU joules=71.629
RESULT mean_total_w=132.38
RESULT before: load=7.5 tj-thermal=59.4C ...
RESULT after:  load=7.5 tj-thermal=58.6C ...

$ box-state energy --json --interval-ms 50 -- ./my_benchmark | tail -1
{"schema":"box-state-energy/v1","unix_ts":1798627330.114,"command":"./my_benchmark","command_argv":["./my_benchmark"],"exit":0,"interval_ms":50,"wall_s":3.008,"samples":56,"rails_detected":5,"joules":{"VDD_GPU":71.629,...},"mean_total_w":132.38,"before":{...box-state/v1...},"after":{...box-state/v1...}}
```

$ box-state tenancy            # exit 0 clean · 10 contended · 20 unknown
{"schema":"box-state-tenancy/v1","tenancy":"contended","label":"contended",...,"reasons":["load 7.62/14 cores over ratio 0.500","gpu util 97.0% over 20.0%","co-tenants running: thor_math@2578"],...}

`RESULT` lines are grep-friendly for CI scripts, quest runners, and witness tapes.
`energy --json` appends one line of `box-state-energy/v1` JSON **after** the RESULT
lines — the RESULT lines stay byte-compatible, so existing adapters keep parsing
them and cell ingestors (fleet-cell, quilt tapes) get a declared schema instead of
synthesizing one.

## Library

```rust
let s = box_state::Snapshot::collect();
println!("{}", s.label());

let meter = box_state::EnergyMeter::start(10); // 10 ms sampling
// ... workload ...
let report = meter.stop();
println!("{:?} J on VDD_GPU over {:.2}s", report.joules.get("VDD_GPU"), report.wall_s);

let guard = box_state::ThermalGuard::default(); // max 90C, 10C below trips
guard.check(&s).expect("too hot to benchmark honestly");
```

## Tenancy (0.3.0): the co-tenancy law as a primitive

A shared box needs a shared hygiene law. The fleet's law was prose plus
per-lane hand-rolled loadavg checks — and lanes labeled inconsistently:
exp16 stamped `contended-box/clean-gpu` off vdd_gpu watts, kv-measurements
cited mid-burst 1-min loadavg cells, and the arena runs its own contention
protocol with a void-rep rule. `box-state tenancy` makes the law citable:

- **Label set:** `clean` · `contended` · `unknown` (unknown = honest default
  when neither load nor memory is readable; every sampler degrades to a
  receipt with a reason, never an error).
- **Signals:** `/proc/loadavg` (1-min over nproc), MemAvailable, GPU hints
  (nvidia-smi utilization if the binary exists and answers within a timeout,
  else vdd_gpu-class hwmon rail watts), named co-tenant processes
  (thor_math / llama-server / ComfyUI in `/proc`), ollama resident models
  (`ollama ps` read-only, only if already installed — nothing is ever started).
- **Defaults (fleet hygiene bar, KAT-pinned):** load1 > nproc × 0.5;
  MemAvailable < 16 GiB; GPU util > 20%; rail > 75 W when util unreadable;
  named co-tenant present ⇒ contended. All overridable via `TenancyConfig`
  or CLI flags (`--load-ratio`, `--mem-min-gib`, `--gpu-busy-pct`,
  `--no-cotenants`, `--no-ollama`) — lanes have different bars.
- **Rule:** any triggered threshold ⇒ contended ⇒ short bursts (≤ 90 s),
  contested reps void or footnoted (the arena's void-rep rule), and the
  receipt travels with the measurement so a reader never has to re-guess
  the box.

```console
$ box-state tenancy > tenancy.json; echo $?
10                                  # 0 clean · 10 contended · 20 unknown
$ box-state tenancy --watch 4 --interval-ms 2000 | tail -1 | jq -r '.tenancy, .explain? // empty'
contended
```

Exit codes gate scripts: `0` clean, `10` contended, `20` unknown (over a
`--watch` series the worst sample wins). The JSON is `box-state-tenancy/v1`
— one line, schema first, no serde, pinned by a golden test so a lane can
paste it into a tape cell payload verbatim. Library: `Tenancy::collect`,
`Tenancy::classify` (pure), `explain()` (`"contended: load 8.1/14 cores over,
mem ok, gpu busy (nvidia-smi)"`).

## Honest caveats (learned by using it)

- **Rail overlap**: the scan finds every hwmon chip with voltage+current pairs. On Thor that
  includes `ina238_in1` (~67 W at idle-load), which appears to measure total feed — summing all
  rails therefore double-counts. `mean_total_w` is the *sum of reported rails*; use per-rail
  numbers for attribution.
- **Clock units**: devfreq `cur_freq` is documented in kHz, but this device reports Hz
  (1 575 000 000 = 1.575 GHz). Since 0.2.0 the JSON normalizes by magnitude
  (`normalize_freq_hz`) and emits honest **`freqs_hz`**; **`freqs_khz`** is kept for one
  deprecation cycle, now truly kHz (Hz ÷ 1000). Before 0.2.0 `freqs_khz` carried the raw
  Hz reading — a 1000× bug bait found by the grid PoC; if you compensated for it, switch
  to `freqs_hz`.
- Sampling integrates trapezoidally (µW × dt); at 50 ms on a box whose rails move with DVFS the
  error is bounded by the sample interval — state it when you publish joules.

## Provenance

Patterns distilled from the fleet's own measurement harnesses on this machine (energy-sampling
cuBLASLt benches, thermal-guarded determinism sweeps). Clean-room; no third-party code.
See PROVENANCE.md.
