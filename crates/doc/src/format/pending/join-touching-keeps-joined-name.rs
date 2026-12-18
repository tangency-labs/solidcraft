//! A join that keeps touching pieces apart (`touching: separate`) now leaves the body's name on
//! the piece the join's own material went into, and splits off the piece it only touches (#27102:
//! a spoke joined to a rim and tangent to a hub of the same body keeps the rim as the body and
//! splits off the hub). Before, a piece of the body the join left as it was kept the name, and the
//! piece holding the tool was split off. Nothing new is saved and no design is rewritten: an older
//! design whose join split a body this way opens with its pieces' names swapped, the one that
//! holds the joined material taking the body's name. The last release opens a design saved with
//! this change with a warning about the newer format and names those pieces as it did before.
