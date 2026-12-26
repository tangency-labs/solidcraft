//! A dimension on an annotation plane whose projected geometry the model doesn't have stays, with
//! that geometry as it last was, in a link of the plane's sketch beside the projection it comes
//! from: frozen, hidden and lost, with the projection's id and `.kept` after it. Once the
//! projection has the geometry again the dimension goes back to it, and the link goes. Older
//! designs have no such links and open as before; a dimension that went from one isn't brought back.
//! The last release opens a design that has one with a warning about the newer format. It reads the
//! link as any frozen projection: the dimension keeps the value it last had, and doesn't go back
//! when the model has its geometry again.
