//! A thin Extrude of picked areas saves `outline: true` in its `thin` wall (#29484): the wall
//! follows the outline of the extrude's `profiles`, only the pieces of its curves that bound
//! them, so it stops at the areas' corners where curves cross. Nothing changes for older designs:
//! their walls hold no `outline` and keep following each whole curve, so this change has no step.
//! The last release opens a design with this change with a warning about the newer format and
//! ignores the field it does not know: such a wall is built along its whole curves there.
