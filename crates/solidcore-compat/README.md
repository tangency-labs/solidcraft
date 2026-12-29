# solidcraft-solidcore-compat

Opens bodies saved by SolidCraft before it ran on scx, when its kernel was solidcore, as scx bodies.
Only older files hold such records; new files never do, and nothing here writes one.

## What it handles

- solidcore's native body file, `SCBREP05`: a tagged binary tree of values.
- Bodies opened exactly as recorded, or healed.
- Sizes and depths checked against limits before anything is allocated.

## Main entry points

- `decode_value`: bytes to a `Value` tree, or a `DecodeCause`.
- `read`: bytes to `Saved`, the record as plain data.
- `open`: the record to a finished body, with `Trust::Exact` or `Trust::Heal`.
- `RecordIndex`: which entity of the body each entry of the record became.
- `Limits`, `ReadError`, `OpenError`.

## How it fits

- Used by the kernel adapter (`crates/kernel`) alone: `scx::read_saved` for a design's saved bodies
  and `step_in/part.rs` for an old import's records.
- Builds on scx (`scx-num`, `scx-nurbs`, `scx-nurbs-surface`, `scx-curve`, `scx-surface`, `scx-brep`,
  `scx-stitch`) and on no SolidCraft crate.
- Moved from scx's `crates/scx-import-sc` (`f2c71fb370`). Licensed under Apache-2.0, as scx is.
