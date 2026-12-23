//! A sheet metal body saves `own_faces` where a feature moved an end of the sheet in across a bend:
//! the sheet holds the change, and the body keeps that end as one face. It is saved with the built
//! model only, never with the features, so an older design needs no step: it is built again as it
//! opens, which sets it. The last release warns about the newer format number and builds the model
//! again without it: the body is the same, and its flat pattern is refused, as it was there.
