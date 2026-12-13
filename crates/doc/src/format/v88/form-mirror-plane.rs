//! A Form's symmetry can carry `normal`: the unit normal, in the Form's local frame, of a mirror
//! plane other than the Form's own YZ, XZ or XY plane, which Make Symmetric sets up. The plane is
//! then the points whose dot product with `normal` is `origin`, and `axis` names the normal's
//! largest component. It is saved only for such a plane; a mirror about the Form's own planes is
//! saved as before, an offset one too. An older design has none, and its Forms keep their
//! axis-plane symmetry. The last release opens a design with such a plane with a warning
//! that a newer SolidCraft saved it: its symmetry reader refuses the unknown key, so that Form
//! feature keeps its place on the timeline as a placeholder that reports an error when evaluated,
//! and saving writes it back unchanged.
