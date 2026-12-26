//! An offset-curve sketch link (`{"type": "face_offset", ...}`, #22414) can save
//! `"across_smooth_edges": true` (#34046, #35317): the offset runs on across the edges where its face
//! meets another of the body smoothly, and from an edge along the edges continuing it tangentially.
//! Every new offset saves it. It is left out when false, and a design without it means what it meant:
//! the offset is cut at the edge of the face picked, when the design opens, when it is rebuilt and
//! when the link's other values are edited, so what is built on its curves goes on following. Nothing
//! is rewritten. The last release warns about the newer format number, says it does not read the
//! field, cuts the offset at the edge of its face when it rebuilds it, and keeps the field when it
//! saves: here the offset then runs on again.
