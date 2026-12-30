//! Save the words or mark a feature control frame has beside its tolerance value (#30321), as the
//! frame's `tolerance_text`, left out when it has none. Older drawings' frames have none and look as
//! before; nothing is rewritten. The last release can't read the key, so it warns about the newer
//! format number, sets aside only the frames that have such a text, keeps them through a save, and
//! opens the rest.
