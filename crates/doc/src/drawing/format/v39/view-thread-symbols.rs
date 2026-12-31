//! A drawing view can draw the design's modelled threads as thread symbols, as a cosmetic thread is
//! drawn (#30710): its settings save `thread_symbols: true`, or `false` for a view that draws the
//! grooves whatever its parent does. It follows the view's parent as `shows` does. An older drawing
//! has none, and each view draws the grooves as before; nothing is rewritten, so this change has no
//! step.
//!
//! The last release opens a drawing that has it with a warning about the newer format: it sets aside
//! each view that saves it, with the views projected or cut from it and the dimensions, balloons and
//! notes on them, lists them as not understood, and keeps them unchanged through a save.
