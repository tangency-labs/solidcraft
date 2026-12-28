//! Save the pieces of a weld's path that are not welded: `sections` of a fillet, butt, edge or seam weld
//! without `spans`, each the `number` of a flat or a bend of the path (1 the first from its start) with
//! `skip`, and `other_side` for the other side's. A weld laid whole saves no `sections`, and older designs
//! have none without `spans`: they are laid whole as before. The last release warns about the newer format
//! and preserves the weld data it cannot read when saving.
