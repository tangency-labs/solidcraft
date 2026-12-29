//! A drawing's named point (`ModelPoint`) can now be the virtual sharp where two named lines
//! intersect (`{"intersection": {"a": …, "b": …}}`), each line being a straight edge
//! (`{"edge": ModelEdge}`) or the axis of a cylinder or cone face (`{"axis": ModelFace}`), in
//! dimensions, manual centre lines, notes and placed symbols. Older drawings only have body
//! corner and circle-centre points and open unchanged. The last release does not know the
//! `intersection` shape on `ModelPoint`: it warns about the newer format number, opens the rest
//! of the drawing and keeps any record with an intersection point untouched.
