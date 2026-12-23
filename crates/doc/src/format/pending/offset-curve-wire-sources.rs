//! A 3D curve of an offset curve's link can save `source`: the persistent name of the model edge or
//! face the picked source runs on along that the curve comes from, where that is not the picked
//! source itself (#34046). A refresh keeps a curve's id only with a curve from the same piece, so a
//! feature built on one is not built on another when a piece comes or goes. Older designs have no
//! `source`: there every curve of an offset came from the picked source, which is what none says.
//! Nothing is rewritten. The last release warns about the newer format number, opens what it can
//! read and keeps the rest; it gives ids by the order of the curves.
