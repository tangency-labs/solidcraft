//! A Fillet or Chamfer saves `opens_cavities`: a tapered, variable-radius or chord-length fillet,
//! or a chamfer of two sizes, that reaches a closed cavity inside the part opens the cavity into
//! its new face, where it was built straight through it, leaving faces that cross the cavity's
//! walls (#36428). New features are saved with it. An older design has none, so its blend is
//! built as it was and the features made on the cavity's walls after it stay. The last release
//! warns about the newer format number, opens what it can read and keeps the rest.
