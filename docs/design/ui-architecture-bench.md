# UI frame-cost baseline

Run each measurement from the workspace root.

| Measurement | Command |
| --- | --- |
| Frame timing with the system allocator | `cargo bench -p solidcraft-ui-egui --bench ui_modules --features bench-support` |
| Allocations and bytes per frame with dhat | `cargo bench -p solidcraft-ui-egui --bench ui_modules --features bench-allocs` |

Both modes draw the real Design workspace headlessly at 1600 × 1000 logical points with the full Model ribbon (the SOLID tab alias). Fixture commands create 90 empty sketches in one component and place it 50 times. The benchmark expands all folds and counts the Browser rows once before measurement.

| Scenario | Work in each frame |
| --- | --- |
| `warm_idle` | Redraw the expanded Browser, History and ribbon with no input. |
| `warm_scroll` | Send one row height of wheel input over the Browser. |
| `selection_change` | Draw a different sketch selected through the Browser click handler's `select.set` command. |
| `cold_rebuild` | Draw after the engine advances the document revision and invalidates the document caches. |
| `ribbon_only` | Redraw with Browser and History closed. The ribbon and the rest of the application shell remain visible. |

Each scenario gets 12 warm-up frames and 60 measured frames. A measured frame includes CPU input handling, app logic, egui layout and paint-shape generation. Selection commands and revision changes run before measurement. Timing runs report median, nearest-rank p90 and minimum frame times in microseconds. Allocation runs report the mean per-frame increases in dhat's cumulative block and byte counts. These counters cover all threads, so background work during a frame can add allocations.

Each run prints its measured columns and writes `$CARGO_TARGET_DIR/ui-modules-bench.json`, defaulting to `target/ui-modules-bench.json`. Unmeasured metrics are `null` in JSON.

## Comparing a PR with its base

Use the same machine, session, build profile and fixture row count for both revisions. Build both first. Save each run's JSON with its revision, measurement mode and round number before the next run overwrites it.

- **Allocation gate.** In each warm scenario (`warm_idle`, `warm_scroll`, `selection_change` and `ribbon_only`), compare allocations per frame and bytes per frame separately. Either value above 1.05 times its base value fails the gate.
  - Each revision must be measured more than once. Repeated runs of the same revision, mode and fixture must agree within 0.05% for both values.
  - If they do not, the measurement is not valid. Something else allocated during the run (background work counts, see above): stop the other work and measure again before comparing.
- **Timing gate.** Individual timing medians can vary by about 20%. Alternate base and head for at least five complete rounds (base, head, base, head, and so on). For each scenario, take the median of the per-round frame medians separately for base and head. A head result above 1.10 times the corresponding base result fails the gate.
