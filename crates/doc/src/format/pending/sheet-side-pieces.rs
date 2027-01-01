//! An edge flange and a hem save `runs_on` once a Break or Trim cut the sketch line that draws their side of
//! a sheet (#43215): for each of their `edges`, by place, the ids of the line's other pieces. While the pieces lie in
//! one line the side is bent as one, as before the cut.
//! An older design has no such key and builds as it did: a flange on one of two pieces stays on that one, and one
//! picked on both keeps two bends. It needs no rewriting. The last release warns about the newer format number and
//! bends only the edge picked, the piece that kept the line's id; it keeps the key when it saves.
