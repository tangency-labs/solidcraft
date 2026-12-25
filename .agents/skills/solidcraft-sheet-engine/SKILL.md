---
name: solidcraft-sheet-engine
description: "Use when changing SolidCraft's sheet metal code: flanges, bends, corners, cuts, Convert, Recognize, the flat pattern, DXF. What a sheet metal part is, why main's code is not the pattern to follow, and what a change must show."
---

# The sheet metal engine

For changing the code. To build a part with the app, read `skills/solidcraft-sheetmetal/SKILL.md`.

## What a sheet metal part is
#6748 is the spec. A part is surfaces in 3D:
- **Panels:** one surface each, of any shape: flat, rolled, conical, free-form.
- **Edges:** where two panels meet, that edge says what happens: a bend, a smooth seam, a rip or a lap.
- **The rule:** thickness, bend radius, K-factor, gap and reliefs.

The solid is made from the surfaces. The flat is made from the surfaces. **Neither is ever made from the other.** No panel is the base, and nothing depends on the order things were made or listed in.

A part that can't unfold still builds, with a warning that it has no flat.

## Main doesn't do this yet
Don't take main's sheet metal code as the pattern, whatever its names and comments say:
- `SurfaceSheet` keeps each panel as a 2D outline and a surface type (plane, cylinder or cone), not as a surface. A panel a later feature adds has no place in space: it lies where its joints fold it.
- `crates/doc/src/sheet_surface_fold.rs` makes the solid by folding the flat. So a shape that can't be laid flat can't be built, and every shape needs a route of its own.
- Older comments on #6748 that send you to `sheet_surface*.rs` are out of date.

This code is being replaced (#6748; the plan is #34174). Bug fixes are welcome, each with a test of the finished part. Don't copy it, and don't build new features or refactors on it.

## What a change must show
A bug fix to main's engine shows 4 and adds no route. Everything else shows all four.

1. **Delete the flat's code. Does the folded solid still build, the same?** If not, the change is flat first.
2. **One route for every shape.** A plate, a closed tube, a cone, a ball and a free-form panel go through the same lines.
3. **Where a closed surface starts is nothing about the part.** Turn the tool round a tube: the same metal is left at every angle.
4. **Numbers worked out by hand in 3D,** and the finished part measured against them. "Surface-first" in a title, a comment or a report proves nothing.

**Main's tests aren't the answer key.** Many take the solid's size from the flat, or only read the 2D outlines. Where one disagrees with the surfaces, work the part out by hand in 3D. If the test is wrong, change it and say why.

## Work on the flat
Reading a finished flat is fine: a DXF, nesting, a bend table. Making a shape there is an exception, and has to show all three:
- **The number is measured on the blank.** Name a part where the same work in 3D gives another shape, both worked out by hand.
- **The result goes back** onto the bend, corner, edge or panel it belongs to.
- **It changes only its own shape,** and never places, measures or refuses anything else.

"The 3D way isn't built yet", "it's simpler on the flat" and "main does it this way" are not reasons.

## Numbers
- A bend's metal is `θ · (R + T/2) · T · length`; its flat is `θ · (R + K · T)` long. Volume equals flat area × thickness only at K 0.5. Don't change one to match the other.
- A bend unfolds at the rule's K unless it has its own, a roll at K 0.5.
- The rule sets every bend's radius. Only a radius typed for that bend beats it. A hem's is half its gap.
