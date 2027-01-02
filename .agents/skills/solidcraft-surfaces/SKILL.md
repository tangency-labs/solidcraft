---
name: solidcraft-surfaces
description: "Use when adding or changing a surface command or the code behind it: keep what builds today building, never lose part of a sheet without a word, reuse the shared jobs, and use the shared parameter names."
---

# Surface rules

For `surface.*` commands and the code behind them, T-spline Surface included. Forms (`form.*`) are separate. The reasons, shared routines, names and defaults are in `docs/design/surfaces.md`. These rules add to `.agents/skills/solidcraft-kernel-rules/SKILL.md` (one implementation, tests with derived values) and `.agents/skills/solidcraft-file-formats/SKILL.md` (saved designs).

## Every surface change
1. **What builds correctly on main keeps building.** A new method covers every input main built. Where it can't yet, fall back to a method that is staying in the code, not to an old path kept only for this. A cancel is not a failure. A valid result may change shape when two implementations become one, if rule 2 is followed. A result that was invalid may become a refusal.
2. **Saved designs are tested.** If a result can move, open a design saved by the last release (its `solidcraft-cli run script.json --save old.sc` makes one). Check that it still builds and, where the result differs, that it says so.
3. **Nothing is lost that the user didn't ask to lose.** A trim drops the side that isn't kept. Otherwise holes, trims and the sheet's other faces stay. If one can't, refuse, or build with a warning that names what was lost.
4. **Editing keeps what the window doesn't show.** A value set by a script, or per pick, survives an edit in the dialog unless the user changes it.
5. **Errors say what to do.** Never a bare status code. Where you can, name the size or level that would work.
6. **Bodies are used where they are shown.** A feature that makes a new body reads its inputs with `state_in_frame`; one that changes a body works in that body's frame (`shown_from`), or moves its result back there, as Surface Trim does. Test with a moved component.
7. **Know of a copy? Name it.** If you fix code that exists twice, say in the PR where the other copy is.

## A new command or option as well
8. **Name the nearest tool**, open PRs included, and say why this isn't an option on it.
9. **Use the shared code.** If the tool extends, trims, stops at a body, offsets, joins or matches, call the routine the doc names, or say in the PR why not.
10. **State the accuracy where the tool fits a face or makes one meet a neighbour.** A fitted face is within 0.001 mm unless the caller sets another value. The reply gives the error (and whether it is proven or sampled), a new spline face's degree and spans, and the gap, angle and curvature difference measured at the neighbour. A plain trim has none of these. Every tool says what it chose for the caller, such as which face it followed.
11. **Say whether it makes a body, changes one, or edits a feature** (as `surface.tspline.move_points` does). A changed body keeps its name and its face names.
12. **Use the names, default levels and forms** in the doc. Released names and defaults stay.
13. **Test the faces, edges and sheets it takes:** a plane, a cylinder and a spline face; a trimmed edge; a closed edge; an edge two faces share; a hole; several faces; a closed sheet. A new command tests each; a new option, those its code changes and at least one curved sheet. Name the untested ones in the PR. Refuse by name what can't work, not what is only untested. Check the shape in the middle, not only at the seams: a surface can meet its neighbours and still balloon.
