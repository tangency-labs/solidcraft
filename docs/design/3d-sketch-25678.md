# 3D sketch: vertex picking, solver constraints and curve errors

Plan for issue #25678. The work lands in pieces, in one PR or several small ones.

## Planned pieces

1. **3D vertex picking.** In a 3D sketch, the ends and points of 3D curves can be picked in the view and in dialogs, the same way 2D sketch points are picked today.
2. **3D solver constraints.** Picked 3D points and curves take constraints in the sketch solver (coincident, distances, and directions along the axes), solved in 3D rather than on a sketch plane.
3. **Curve errors.** Editing commands such as Trim and Extend either work on 3D curves or refuse them with a clear message, instead of failing with an unknown-curve error.

## Ground rules

Each piece is written new for SolidCraft, with regression tests in the existing sketch test files. No code or text from other CAD programs is used.
