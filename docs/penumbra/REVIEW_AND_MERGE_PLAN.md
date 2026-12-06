# Penumbra: review stack and release gates

The original draft [#26356](https://github.com/tangency-labs/solidcraft/pull/26356) stays open as the integration record. The review branches isolate the changes without rewriting that history. Each review branch targets the previous one; this is a review order, not an instruction to merge. No PR is in the merge queue.

> This table is the historical first split. Use [the current ordered map](PR_MERGE_QUEUE.md) for all review drafts and their live bases.

| Order | Draft | Review focus |
| --- | --- | --- |
| 1 | [#26449](https://github.com/tangency-labs/solidcraft/pull/26449) | Native renderer, explicit opt-in route and stable image APIs |
| 2 | [#26450](https://github.com/tangency-labs/solidcraft/pull/26450) | Reproducible validation, fixtures and qualified evidence |
| 3 | [#26451](https://github.com/tangency-labs/solidcraft/pull/26451) | Material closures, aging, lighting and HDRI |
| 4 | [#26452](https://github.com/tangency-labs/solidcraft/pull/26452) | Retained optical boundaries and exact topology |
| 5 | [#26453](https://github.com/tangency-labs/solidcraft/pull/26453) | Optical contact classification and bounded transport |
| 6 | [#26454](https://github.com/tangency-labs/solidcraft/pull/26454) | Tiled Final and experimental workspace routing |
| Optional | [#26455](https://github.com/tangency-labs/solidcraft/pull/26455) | Historical patch archive, excluded from the runtime stack |

The projected archived branch reconstructs the frozen umbrella tree. Excluding that optional archive keeps historical duplicates out of the shipped code. Each new executable or fixture should go into its owning branch; do not make a runtime PR depend on a benchmark or the archive. The first core branch still needs qualification against today's target branch; a clean mechanical merge is not a build or GPU result. Before queuing anything, transplant or rebase the stack in dependency order, review any base drift, run required checks for the exact proposed merge result, and split oversized proof layers further if reviewers cannot isolate failures. Default selection and legacy retirement are later, distinct PRs.

## Findings and proposed refactors

1. **Release blocker: desktop Preview/Final distinction.** The desktop registration in `crates/ui-egui/src/render_workspace_penumbra.rs` opens the interactive Wavefront host; the experimental tiled host in `crates/gpu/src/wavefront/film.rs` is separate. Make profile selection explicit and test desktop workspace preflight, start, progress, cancel and export on the selected host. Preserve the CAD viewport and old image jobs.
2. **Release blocker: saved work.** `crates/engine/src/cmd/render/jobs.rs` correctly refuses incompatible saved settings such as denoise and clamp rather than silently changing the picture. Add versioned migration, named unsupported settings, a rollback path, and save/open/render regression coverage. Keep the legacy renderer accessible until this passes. Keep linear EXR unchanged and denoising an independently qualified derivative.
3. **High: duplicate preparation.** `TiledExecutor::validate_prepared` and `prepare_run` repeat optical preparation, scene lowering and HDR work. First instrument both paths, then introduce an immutable per-job prepared scene under the same memory lease. Test cancellation and exact rejection, retained bytes, and isolation when a CAD scene changes. `retained_separation.rs` also rebuilds spatial contact indexes per candidate pair; reuse by body only inside that immutable job and budget the peak explicitly.
4. **High: dense 8K output.** `TiledExecutor::admit` conservatively sums retained RGBA, PNG upper bound, EXR and geometry. At 7680×4320, the film terms alone are approximately 886 MiB with EXR, and a 730k-triangle scene can exceed the 1,280 MiB guard. Audit lifetimes and consider atomic streaming to disk with explicit retention handles; distinguish PNG-only and EXR budgets. Do not remove the cap to claim support. Qualify 8K plus 2x supersampling on actual dense scenes, including cancellation and resource ceilings.
5. **High: real optical contact.** The exact oracle records retained ray-event ordering for the real toroid/cradle. That is not qualifying native refracted paths. Add a gated native event trace with stable IDs, compare against the independent geometry oracle and controlled near-edge refusals, then qualify transport. Never remove overlapping geometry to report a pass.
6. **Benchmark maintainability.** Keep authored fixtures, synthetic stress controls and application integration receipts distinct. Qualify real Radeon and software Vulkan on matching inputs, then compare raw EXR/alpha and quality at equal time; unit tests for planning or a fake backend cannot establish product readiness. Include original material preservation, full-scene timing and memory, and temporal checks with motion of cameras, lights and objects. Keep upscaling/frame interpolation parked.

No result here establishes parity with Cycles or Substance. The last known tests for an individual stage apply to that exact source and fixture, not automatically to the latest upstream.
