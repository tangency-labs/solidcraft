//! A Fillet or Chamfer on a piece of a face that only a number tells apart (`F1:+z#2`) saves
//! `edge_numbers`: how many pieces the face is in, and the piece's number among the numbers of pieces
//! where it isn't the saved one, once an earlier cut left one more or one less (#45115). After a size
//! change the blend goes by the number for the pieces there are. An older design has none and needs no
//! step: where the saved name still finds the edge at its pick as it opens, the count is read then; where
//! it finds another, the blend stays as it was saved and says so, as before. The last release warns about
//! the newer format number, keeps the field and goes by the saved name alone, as it always did.
