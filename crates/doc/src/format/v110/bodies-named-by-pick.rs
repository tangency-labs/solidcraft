//! An Extrude, a Patch and an Extract Faces that make a body for each pick are saved with
//! `names_by_pick` (#42077): each body has the name slot of its pick, and a pick that makes no body
//! leaves its slot empty, so the later bodies keep their names. An older design opens without the
//! mark, and its bodies are counted as they come out, as before. A command that stores body names
//! sets it on a feature whose picks each make a body, where both ways give the same names; one with
//! a body already missing, or picks that merged, stays as it is. The last release warns about the
//! newer format number and opens the design without the mark: it counts the bodies, so where one is
//! missing the later ones move up a name.
