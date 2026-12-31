# Runtime laws for SolidCraft users

[Plan](SolidCraft_Runtime_Laws_Plan.md) · [Implementation tracker](SolidCraft_Runtime_Laws_Implementation_Tracker.md) · [Learnings](SolidCraft_Runtime_Laws_Learnings.md)

An end user can enter bounded equations in the SolidCraft UI or supply
the same definitions from Python. Changes to formulas, domains or
parameters regenerate editable CAD geometry without rebuilding the app.
The two interfaces use the same validated commands and report the same
errors, including the offending part of the expression.

## Acceptance examples

1. Create a planar NACA 0012 profile from two curve laws, extrude it,
   change the chord and reopen the design. Use a space curve as a sweep path.
2. Define a rectangular patch by three coordinate laws in u and v. Create
   a selectable, orientable sheet face with four actual boundary edges.
   Join a second patch along a common edge and trim the sheet with a wire.
3. Replace the top of a box with a curved law patch meeting all four
   neighbouring faces. Sew one closed solid, section it, cut it, measure
   it and export it. Changing the bulge must preserve valid references.
4. Reproduce a modulated torus and sphere, then create new shapes by
   changing their radial laws. Keep the original compiled examples usable.

For each example, test UI creation and Python editing, then reverse the
roles. Check undo, redo, save, fresh-process reopen and failed-edit rollback.
Preserve source, domains, coefficient bounds and fit settings. Distinguish
the editable law from any fitted representation used by kernel operations
and exchange. Report achieved accuracy separately from the requested
tolerance. Meshes are for viewing and printing only.

The first release may use validated fitted B-rep faces. A fitted face must
be usable in an ordinary sheet or solid body. A complete law-defined solid
alone does not meet the patch requirement. Native kernel evaluation has
its own evidence requirements in the compiled-law programme.
