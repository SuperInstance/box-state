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
```

`RESULT` lines are grep-friendly for CI scripts, quest runners, and witness tapes.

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

## Honest caveats (learned by using it)

- **Rail overlap**: the scan finds every hwmon chip with voltage+current pairs. On Thor that
  includes `ina238_in1` (~67 W at idle-load), which appears to measure total feed — summing all
  rails therefore double-counts. `mean_total_w` is the *sum of reported rails*; use per-rail
  numbers for attribution.
- **Clock units**: devfreq `cur_freq` is documented in kHz, but this device reports Hz
  (1 575 000 000 = 1.575 GHz). The label normalizes by magnitude; the JSON keeps raw values.
- Sampling integrates trapezoidally (µW × dt); at 50 ms on a box whose rails move with DVFS the
  error is bounded by the sample interval — state it when you publish joules.

## Provenance

Patterns distilled from the fleet's own measurement harnesses on this machine (energy-sampling
cuBLASLt benches, thermal-guarded determinism sweeps). Clean-room; no third-party code.
See PROVENANCE.md.
