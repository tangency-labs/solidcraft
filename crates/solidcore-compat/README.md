# scx-import-sc

Opens bodies that solidcore saved, without linking solidcore.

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

scx's own bodies are saved by [scx-record](../scx-record/README.md).

## How it fits

- Builds on [scx-num](../scx-num/README.md), [scx-nurbs](../scx-nurbs/README.md),
  [scx-nurbs-surface](../scx-nurbs-surface/README.md), [scx-curve](../scx-curve/README.md),
  [scx-surface](../scx-surface/README.md), [scx-brep](../scx-brep/README.md) and
  [scx-stitch](../scx-stitch/README.md).
- Used by [scx-rig](../scx-rig/README.md) and [scx-lab-pin](../scx-lab-pin/README.md).

## More

- [Public items](../../docs/api/scx-import-sc.md). This page is generated and may lag behind the
  source.
