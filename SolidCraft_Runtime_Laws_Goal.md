# Runtime laws for SolidCraft users

[Plan](SolidCraft_Runtime_Laws_Plan.md) · [Implementation tracker](SolidCraft_Runtime_Laws_Implementation_Tracker.md) · [Learnings](SolidCraft_Runtime_Laws_Learnings.md)

An end user can enter bounded equations in the SolidCraft UI or supply
the same definitions from Python. Changes to formulas, domains or
parameters regenerate editable CAD geometry without rebuilding the app.
The two interfaces use the same validated commands and report the same
errors, including the offending part of the expression.

The primary goal is the mapping from user expressions to a regular
surface. All three coordinates may depend on both variables. A height
graph is a useful special case. A free sheet should also be usable
without choosing any stock shape. After the geometry checks pass,
investigate thickening a sheet into a solid, including how to reject
offsets that fold or intersect.

## First editable feature

Create a **Law Patch** under Surface → Create or call
`surface.law_patch` from Python. Start with a rectangular sheet whose
height is a polynomial in its two coordinates. Save the design, close
it and edit the height or a bounded coefficient without any companion
files. When the sheet forms a lid, one edit must rebuild the stitched
solid. Reject unsupported formulas and out-of-range values while
preserving the last good model. This is the first part of examples 2
and 3 below. The tracker records which checks have passed.

For an independent XYZ patch, enter all three expressions, u and v
limits, a position tolerance and any local coefficients. The equation
text and these settings should survive save and reopen. A user should
be able to edit just one coefficient without supplying the other inputs
again or rebuilding the software.

## Editable law curves

In a sketch, open **Create → Equation Curve** and select **Law Curve**
under **Form**. Enter x(t), y(t), an increasing numeric t range, the
position tolerance in mm and any named coefficients. Enable **3D Sketch**
to enter z(t) as well. Use the same law syntax as Law Patch. Editing
the equation curve should restore the exact source and coefficient limits.
A planar curve can form a profile and a space curve can supply a path.

The default example is `x = 40*t`, `y = A*sin(6*t)` over [0, 1], with
A = 5 in [0, 10]. For a circular profile try `10*cos(t)`, `10*sin(t)`
over [0, 6.283185307179586]. A third equation `2*t` gives a helix.

## Acceptance examples

The shared language includes `sin`, `cos`, `ln`, `exp` and `sqrt`.
Reserve each function name. Allow a zero square root for point values,
including a sampled curve endpoint. Both Law Curve and Law Patch need
derivatives to check a fit, so keep square root and logarithm inputs
strictly positive over the full domain and coefficient ranges. For a
square-root nose starting at zero use `x = t*t`, `y = t` with t ≥ 0.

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
5. Use the same height equation over a rectangular or circular footprint.
   Keep the blank's base and sides, trim the roof to the footprint and
   edit the equation after reopening. Show both a level circular rim
   and a rim with alternating peaks and valleys. Test a damped circular
   ripple on a cylinder as a nonpolynomial, editable roof.
6. Show how to turn two specific self-intersecting surfaces into sound
   solids. Keep the supplied domains. Identify every trim, bridge or
   change of thickness explicitly. Provide a section of the Klein bottle
   wall and a filled two-lobe Roman surface. These examples inform the
   design of later tools for singular surfaces.
7. Resolve at least ten complete circular crests on a rectangular block.
   On a cylinder, reproduce circular membrane mode (3,3) with six
   alternating lobes per band, three nodal diameters and two internal
   circles. Keep the same circular mode on a second solid with a square
   border. Validate the heights in the actual exports.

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
