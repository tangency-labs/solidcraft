//! A drawing view can leave out the lines of the bodies whose edge lines the design hides (Hide Edge
//! Lines, `body.edge_lines`), such as thin raised lettering (#37057): its settings save
//! `follow_edge_lines: true`, or `false` for a view that draws them whatever its parent does. It
//! follows the view's parent as `shows` does. An older drawing has none, and each view draws the
//! lines of every body as before; nothing is rewritten, so this change has no step.
//!
//! The last release opens a drawing that has it with a warning about the newer format: it sets aside
//! each view that saves it, with the views projected or cut from it and the dimensions, balloons and
//! notes on them, lists them as not understood, and keeps them unchanged through a save.
