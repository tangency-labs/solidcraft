//! A sketch link to an edge whose name holds a numbered face (`F2:top#2`) saves `numbered_piece`
//! when the body had that very piece as the link was read (#41339). When the piece's face is whole
//! again, its arc then becomes the whole edge. An older design's links have none, as such a number
//! can be one an older build gave the halves of a whole circle: they keep their arcs, as they did.
//! The last release warns about the newer format number, opens what it can read and keeps the rest:
//! it ignores `numbered_piece`, and can keep an arc where the edge is a whole circle.
