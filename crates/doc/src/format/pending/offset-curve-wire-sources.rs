//! A 3D curve of an offset curve's link can save `source` (#34046): `piece`, the persistent name of
//! the model edge or face the picked source runs on along that the curve comes from, where that is not
//! the picked source itself, and `spans`, the parts of that piece it comes from, each from and to in mm
//! from the piece's start (from is the larger where the piece is read against its own curve), with
//! the length of the whole piece. A refresh keeps a curve's id only with a curve from the same piece and place
//! along it, so a feature built on one is not built on another when one comes or goes. Older designs
//! have no `source`: there every curve of an offset came from the picked source, which is what none
//! says, and they keep their ids by their order, as they did, until the sketch or the link is changed.
//! Nothing is rewritten. The last release warns about the newer format number, opens what it can
//! read and keeps the rest; it gives ids by the order of the curves.
//!
//! The `side` such a link keeps (`sketch-link-face-offset-side.rs`) is told on the face the link picks.
//! On a face joined smoothly to that one it is the same side of the source, so one `side` stands for a
//! source that runs over several faces, or that has moved onto another of them.
