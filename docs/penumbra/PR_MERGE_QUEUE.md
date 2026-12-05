# Penumbra review stack and merge queue

**2026-12-05 snapshot: review order, not authorization to enqueue.**
All PRs below are open drafts. The actual Penumbra merge queue remains
empty. GitHub's `CLEAN` status describes merge mechanics, not approval,
CI, qualification, or production readiness. Heads are abbreviated below;
recheck them and the current base before retargeting.

The branch names in the table are relative to `penumbra/review/` unless
stated otherwise. File counts are three-dot diffs from each recorded base
branch, not the aggregate umbrella diff.

| PR | Current base → head | Head SHA | Files | Review purpose |
| --- | --- | --- | ---: | --- |
| [#26449](https://github.com/tangency-labs/solidcraft/pull/26449) | `main` → `01-native-core` | `80bc024c1a` | 34 | Explicit opt-in; invariant legacy default |
| [#26450](https://github.com/tangency-labs/solidcraft/pull/26450) | `01-native-core` → `02-native-qualification` | `606a60f86f` | 113 | Native examples and retained proof |
| [#26451](https://github.com/tangency-labs/solidcraft/pull/26451) | `02-native-qualification` → `03-materials-and-lighting` | `9ee9d996c8` | 79 | CAD materials, aging, HDRI and exports |
| [#26452](https://github.com/tangency-labs/solidcraft/pull/26452) | `03-materials-and-lighting` → `04-optical-boundaries` | `bf69e8f719` | 22 | Bounded optical geometry and validation |
| [#26453](https://github.com/tangency-labs/solidcraft/pull/26453) | `04-optical-boundaries` → `05-optical-contact-transport` | `e9e2385a91` | 52 | Optical contact and light transport experiments |
| [#26461](https://github.com/tangency-labs/solidcraft/pull/26461) | `05-optical-contact-transport` → `toroid-contact-evidence` | `a981d1d1f8` | 3 | Optional standalone evidence; no engine edits |
| [#26454](https://github.com/tangency-labs/solidcraft/pull/26454) | `05-optical-contact-transport` → `06-tiled-workspace` | `040a7060e6` | 20 | Tiled Final and saved-scene preflight |
| [#26457](https://github.com/tangency-labs/solidcraft/pull/26457) | `06-tiled-workspace` → `final-capacity` | `e1545a288e` | 5 | Capacity and negotiated bindings; not a full Opus 8K qualification |
| [#26458](https://github.com/tangency-labs/solidcraft/pull/26458) | `final-capacity` → `final-optical-placement` | `3ec36c0c51` | 10 | Dispersed optics and tiled sample diagnostics |
| [#26456](https://github.com/tangency-labs/solidcraft/pull/26456) | `06-tiled-workspace` → `07-opus-v` | `ca0863c952` | 10 | Benchmark fixture and compatibility evidence |
| [#26810](https://github.com/tangency-labs/solidcraft/pull/26810) | `07-opus-v` → `08-animation-workspace` | `8791769975` | 3 | Opus-first Animation Workspace contract |
| [#26815](https://github.com/tangency-labs/solidcraft/pull/26815) | `08-animation-workspace` → `09-animation-native-poses` | `81998c9212` | 2 | Read-only poses from the existing Motion solver |

## Recommended landing sequence (once independently reviewed)

1. Land the spine #26449 → #26450 → #26451 → #26452 → #26453. Optional
   evidence #26461 can be reviewed and landed after #26453; it is not a
   prerequisite for #26454 and does not replace a runtime contact fix.
2. Land #26454. From that base there are two independent lanes:
   **optics/capacity** #26457 → #26458 and **fixture/animation**
   #26456 → #26810 → #26815. Review in parallel; default to landing the
   capacity/optics lane first for the future full-scene benchmark.
   Point-in-time dry-run merge-tree checks for #26461/#26454,
   #26456/#26457, #26456/#26458, #26810/#26458 and #26815/#26458
   were clean; their direct path sets are disjoint. This is not a test of
   their composed runtime behavior.
3. After each predecessor actually lands, confirm that its change is in
   `main`, retarget the next eligible draft deliberately and check the new
   three-dot file list. If the merge method squashes the parent, rebuild or
   rebase only the child's intended delta onto the new `main`; merely
   retargeting can make already-landed parent changes reappear in the diff.
   Require review and fresh CI on the actual merge candidate. Do not clear
   drafts, enqueue, or merge merely because this document lists an order.

## Exclusions and work not yet split

- [#26356](https://github.com/tangency-labs/solidcraft/pull/26356),
  `main` → `penumbra/development`, is the overlapping experimental
  umbrella and progress record. Do not merge it alongside the stack.
- [#26455](https://github.com/tangency-labs/solidcraft/pull/26455),
  `06-tiled-workspace` → `archive-experiments` (`8b233ee73c`), adds
  71 historical patch files. It is an optional archive, not a lane or
  required successor.
- The umbrella fixed-origin patch cannot be applied verbatim to
  #26454, #26457 or #26458 because the older branches prepare, validate
  and reset tiles differently. A narrow isolated re-port built against
  the exact #26458 GPU source and the pinned qualification harness.
  Two distinct camera targets keep framing and match the original
  route's image and alpha exactly on Radeon and llvmpipe; maximum
  linear RGB difference is 1.193e-7. The retained authored moving-camera
  controls reach the same earlier optical overlap refusal, without
  dropping geometry or submitting a render. This is not a full native
  frame or full-branch build and merge, and no new PR was queued here.
- Keep Opus as an acceptance fixture for general SolidCraft joints and
  Animation Workspace, not a separate user animation engine. #26810 is
  a contract and control-reuse plan; #26815 provides native read-only
  pose evaluation. Neither qualifies a production animation workspace,
  default switch, finished temporal denoise, or final 4K video.
- Both animation drafts initially failed only the description's default
  declaration check. With `Changes a default: no` recorded, the
  [#26810 PR checks](https://github.com/tangency-labs/solidcraft/actions/runs/47529213590/job/145702421379)
  and [#26815 PR checks](https://github.com/tangency-labs/solidcraft/actions/runs/47529217489/job/145702432635)
  passed on the same commits. Draft build jobs were skipped. Do not treat
  these metadata checks or the focused local tests as a full CI run.
- Require saved-project cold reopening, unchanged legacy/default and
  unsupported-feature refusals, desktop Live/Final registration tests,
  and app-level image/EXR parity on Radeon and software before default
  migration. Full Opus optics and 8K image qualification remain distinct
  from synthetic capacity evidence. Do not remove legacy or enqueue a
  default-switch PR until those independent gates pass.

## Repeatable metadata audit

Capture the drafts with `gh pr view <number> -R tangency-labs/solidcraft
--json number,baseRefName,headRefName,headRefOid,state,isDraft,mergeStateStatus`
into separate `<number>.json` files, then run
`python tools/penumbra/checks/check_review_stack.py docs/penumbra/PR_MERGE_QUEUE.md <capture-dir>/*.json`.
This compares the whole captured inventory with the ordered table, checks
pinned heads, parent branch names, and open/draft state. Merge mechanics
are reported separately; even a clean result cannot certify ancestry from
source trees, CI, or authorize merge. The 16:17 UTC capture validated all
12 drafts; GitHub returned `UNKNOWN` for #26449 and `CLEAN` for the
other 11. Never interpret `UNKNOWN` as a clean merge.
