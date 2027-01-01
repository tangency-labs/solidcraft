//! The wings one Flange bends up from several edges of a converted or recognized sheet are told apart
//! by the edge each was bent up from: a face of theirs that nothing around it tells apart is its
//! face qualified by that rim (`F4:top#[F4:edge:F3:side(F2:side:l2|F2:start)]`), where it was
//! numbered by place (`F4:top#2`). Designs save these names in references made on a wing (a sketch
//! attached to it), and the model cache holds, with each such panel, the rim it was bent up from
//! (`edge`). Each face keeps its number as its former name, so a reference an older design saved
//! still finds the same wing, and every result is unchanged. The last release warns about the newer
//! format number; there, a sketch attached to such a wing asks for its face again.
