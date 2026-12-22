---
name: solidcraft-surfaces
description: "Use when adding or changing a surface command or the code behind it: keep what builds today building, never lose part of a sheet without a word, reuse the shared jobs, and use the shared parameter names."
---

# Surface rules

For `surface.*` commands and the code behind them, T-spline Surface included. Forms (`form.*`) are separate. The shared routines, parameter names and open questions are in `docs/design/surfaces.md`. These rules add to `.agents/skills/solidcraft-kernel-rules/SKILL.md` (one implementation, tests with derived values) and `.agents/skills/solidcraft-file-formats/SKILL.md` (saved designs).

## Every surface change
1. **What builds correctly on main keeps building.** If a new method fails on an input main handled, fall back to main's result. Always pass on a cancel. A result that was invalid may become a refusal.
2. **Saved designs are tested.** If a result can move, open a design saved by the last release. Check that it still builds and, where the result differs, that it says so.
3. **Nothing is lost without a word.** Holes, trims and the sheet's other faces stay. If one can't, refuse, or build with a warning that names what was lost.
4. **Editing keeps what the window doesn't show.** A value set by a script, or per pick, survives an edit in the dialog unless the user changes it.
5. **Errors say what to do.** Never a bare status code.
6. **Bodies are used where they are shown.** A feature that makes a new body reads its inputs with `state_in_frame`; one that changes a body works in that body's frame (`shown_from`), or moves its result back there, as Surface Trim does. Test with a moved component.
7. **Know of a copy? Name it.** If you fix code that exists twice, say in the PR where the other copy is.

## A new command or option as well
8. **Name the nearest tool**, open PRs included, and say why this isn't an option on it.
9. **Start from the shared jobs** in the doc, where one applies: extend, trim, offset, join, match.
10. **State the accuracy.** Hold a documented tolerance, or give the error in the reply, and say whether it is proven or sampled. For a new spline face, also give its degree and spans, and the gap, angle and curvature difference measured where it meets a neighbour.
11. **Say whether it makes a body, changes one, or edits a feature** (as `surface.tspline.move_points` does). A changed body keeps its name and its face names.
12. **Use the parameter names** in the doc. Released names stay.
13. **If it takes faces, edges or sheets, test each of these or refuse it by name:** a plane, a cylinder and a spline face; a trimmed edge; a hole; several faces; a closed sheet.
