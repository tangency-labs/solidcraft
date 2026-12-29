//! A curve made on a face (a sketch link `helix`, `iso` or `on_surface`) saves the persistent name
//! of that face (`face_name`), and the point it had then (`face_name_at`). The curve follows the
//! face by that name, and the sketch says so when the face is gone (#43569); by the point alone it
//! went to another face that was nearer. The name counts only while the link still has that point. An
//! older design has no name: its curves lie on the face nearest their point, as before, and get the
//! name when their sketch is next edited. The last release opens a design saved with this with a
//! warning about the newer format number and finds the face by the point, as it always did; where it
//! picks another face for the curve, the point it saves no longer goes with the name, and the point
//! decides here too. A face named by a place in the kernel's order (`F3:face:0`, a
//! Midsurface's sheet, or the offset of one) gives no name to save: an edit can give that number to
//! another face. The number of an imported body's face is its place in the file, and is saved.
