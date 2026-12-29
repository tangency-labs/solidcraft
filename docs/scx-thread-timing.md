# Threads on scx: where the "> 5 min" came from (partial, handed off 2026-12-06)

This answers the request to reproduce gap 1's claim that "booleans on threaded bodies take over 5
minutes". It was cut short on purpose. What follows is measured. What is still open is listed at
the end.

## Measured at

- scx `1b9af5812` (tangency-labs/scx main, 2026-12-06 01:23 +0100).
- solidcraft branch `scx-prototype` on brett19/solidcraft.
- Release build (`cargo build --release -p solidcraft-cli`) on Linux (WSL2).

## Where the original figure came from (said plainly)

The figure came from the kernel rig on scx `133bdf155`, with a dev build (opt-level 1, deps at
2). Twelve thread and coil cases hit the rig's 300 s per-case timeout. Their logs showed only the
thread's sweep falling back to solidcore before the timeout. I **inferred** "booleans" from that.
Neither the boolean nor any other single operation was timed. **That attribution was wrong**;
see below.

## Reproduce

```sh
cd solidcraft   # branch scx-prototype
cargo build --release -p solidcraft-cli
# scx with thread bodies adopted (how the rig ran on 133bdf155):
SC_ADOPT_SWEEPS=1 RUST_LOG=warn target/release/solidcraft-cli kernel-cases tests/kernel-cases/threads/2152-m3x0.2-thread-in-3mm-hole
# solidcore alone:
SOLIDCRAFT_KERNEL=solidcore target/release/solidcraft-cli kernel-cases tests/kernel-cases/threads/2152-m3x0.2-thread-in-3mm-hole
```

`SC_ADOPT_SWEEPS=1` turns off the adapter's guard, which today keeps any body with a solidcore
`Sweep` face on solidcore (`crates/kernel-scx/src/lib.rs`, `adopt`).

Each case is a recipe, for example `threads/2152` is:
1. `solid.cylinder` r 5, h 2.
2. `solid.hole` Ø 3 at the top.
3. `solid.thread` M3×0.2, modelled, on the hole's face.

The thread command:
1. Sweeps the thread on solidcore. scx refuses: the sweep has procedural walls.
2. scx adopts the solidcore sweep record (52 faces, 0.47 MB) through
   `solidcraft_solidcore_compat::read` + `open(Trust::Heal)`.
3. scx runs the boolean.
4. SolidCraft checks the result with `HeldBody::check`, which is
   `scx_check::check(body, cx, Scope::Full)` under a 2^30 work budget
   (`crates/kernel-scx/src/queries.rs`, `check`).

## Whole-case wall times (release, 900 s cap)

| Case | scx, adopted | solidcore | scx, guard on |
|---|---|---|---|
| threads/2152 M3×0.2 in 3 mm hole | **> 900 s** (timeout) | 2.7 s | 2.5 s |
| threads/2406 M8 in 6.8 mm pilot | **> 900 s** (timeout) | 2.2 s | 2.1 s |
| threads/2526 three threads in one body | 736 s, FAIL | 13.9 s | 15.1 s |
| threads/3952 thread in blind hole of revolved ring | 590 s, FAIL | 3.8 s | 3.1 s |
| threads/4191 box joined over thread | 632 s, FAIL, 976 MB | 12.5 s | 11.6 s |
| threads/4726 M48×0.75, 25 mm | 365 s, PASS, **23 GB peak** | 8.0 s | 9.9 s |
| sweeps/793 coil split by a plane | **> 900 s** (timeout) | 1.6 s | 1.6 s |
| booleans/4431 tapered text cut | 218 s, PASS | 8.7 s | 216 s |

The FAILs in 2526, 3952 and 4191 are SMLib refusing the record of scx's result, after scx's check
did not certify it. 4431 has no thread. It is slow on scx either way and was not looked at.

## Per-operation times, scx adopted

| Case | Adopt (read + open) | Boolean, whole route | Of which record assembly (SolidCraft) |
|---|---|---|---|
| 2152 | 0.16 s (52 faces) | 2.3 s, ok | 1.6 s |
| 3952 | 0.26 s (72 faces) | 4.3 s, ok | 3.5 s |
| 2526 | 0.53 s (128 faces) | 3.7 s, ok | n/a |
| 4191 | 0.75 s (212 faces) | 7.4 s, ok | n/a |
| 793 | 0.04 s | 6.7 s, ok; then 5.9 s, failed in assembly | n/a |
| 4431 | 0.36 s (510 faces) | 7.7 s, ok | n/a |
| **4726** | 0.57 s (146 faces) | **343 s**, then failed in record assembly (pcurves failed on 3 of 6 faces) | n/a |

This agrees with scx's own numbers: adoption and booleans on threads are fast. The exception is
4726. There, how the 343 s splits between `scx_boolean` and SolidCraft's export or assembly was
**not** measured, and neither was the 23 GB.

## Where the time goes in 2152: `scx_check` `Scope::Full`

After the boolean (2.3 s), every routed operation and query finishes, up to the validity check.
Eight gdb samples of all threads, taken over 56 s during the stall, all have the one busy thread
in scx's checker:

```
scx_surface::interval  signed_product / general_product / mul   (interval.rs:476-520)
scx_surface::jet::interval mul                                   (jet/interval.rs:97)
scx_surface::gap  q / piece / over / search_from / nearest       (gap.rs:546-2021)
scx_surface::gap  point_curve_gap (gap.rs:2151) | curve_curve_gap
scx_check::cross  sd / score / piece / search / verdict           (cross.rs:1789-2228)
scx_check::cross  pair (cross.rs:641) / run_pairs (264) / run (239)
scx_check::findings check_proved (findings.rs:874) / check (766)
solidcraft kernel-scx queries::check (queries.rs, Scope::Full, budget 2^30)
solidcraft kernel validation::held_check / check_imported         (validation.rs:246-263)
```

The result body has 7 faces, among them the thread wall carried as the NURBS net from solidcore's
`Sweep` record.

The same check ran under the 2^30 budget and did not stop within 15 minutes. Either the budget
charge rate is low on this path, or the work is not budgeted.

## Not done (for scx to pick up)

1. Time `scx_check::check` alone on 2152's result body, `Scope::Import` against `Full`. Report
   `PlainCx::charged()` afterwards. This tells whether the cross pairs are budgeted. A probe for
   this was written but not run: it dumps the body with `scx_record::encode` and times both
   scopes.
2. Split 4726's 343 s and 23 GB between `scx_boolean::boolean` and SolidCraft's
   `exact::exact` / `assemble`.
3. 2406 and 793 are assumed to stall in the same check, but they were not sampled.
4. Whether the 2526, 3952 and 4191 FAILs are only "check did not certify, SMLib then refused the
   scx-made record" or real defects in the result.

## What this means for gap 1

- The "booleans take > 5 min" wording is **withdrawn**.
- The measured slow spot in 2152 is `scx_check` `Scope::Full` on a body carrying an adopted thread
  net. It does not finish under a 2^30 budget, against 2.7 s for the whole case on solidcore.
- 4726's boolean route (343 s, 23 GB) is the one case where the operation itself is slow, but it
  has not been split yet.

PF1270 (exact screw surfaces) is not evidenced by any of this: nothing here was timed with exact
screws.
