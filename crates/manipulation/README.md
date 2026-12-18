# Manipulation conformance

Run the headless fixture and print its per-operation report with

```sh
cargo test --profile ci -p solidcraft-manipulation --test resolver conformance -- --nocapture
```

## What the report means

Pass a validated `ManipulationSet`, the host's `HostCaps`, the negotiated
version, the matching `ExactRoutes` and a predicate for supported motions to `coverage::report`.
Declare revision-bearing `SetAt` support separately from ordinary `Set`. A translation
needs both pair actions in the same canvas at the current attempt revision.
Evaluate the report before projecting the snapshot with
`Node::for_manipulation_version`. Check each operation ID in the report.

- `Direct` requires a pointing input, a compatible canvas presenter and a
  semantic route for exact entry and completion.
- `ExactOnly(reason)` keeps semantic fields available when direct input is
  unavailable. A missing presenter and an older protocol are distinct reasons.
- `Unsupported(reason)` means the host cannot use the complete semantic route.

`Report::all_direct()` requires a nonempty set with direct support for every
operation. The report describes declared capabilities. It cannot certify
input hardware, hit testing, rendering, accessibility or tracking quality.

## Replay

The fixture in `tests/resolver.rs` presents one tool through the intent runtime.
Mouse, coarse touch without hover, pen and controller profiles supply rays.
Near-hand input supplies a point. Keyboard and agent profiles use exact fields.
A second mouse run negotiates no manipulation version and receives a section containing the
fallback group. That host posts no canvas messages.

Every profile previews and cancels each edit before committing it again.
Depth changes from 12 to 18 mm, angle from zero to a quarter turn, and offsets
from (2, −1) to (−3, 4) mm. The exact pair uses two staged fields and an
explicit accept or cancel action. Both paths pass a complete pair to one
reducer. The replay compares batched input with separate frames and extra
spatial samples, including the preview inputs and cancellation boundary.

The resolver, queue, module dispatch, edit session and effects are real.
The fixture records Apply arguments and one undo entry in memory. It does
not run a modelling command, rebuild a part or exercise a production panel.
Each tool migration must verify those boundaries on its own command.
