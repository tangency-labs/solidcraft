//! Save that a radius dimension's line is jogged and starts near the arc, not at its centre (#33719),
//! as the dimension's `jogged`, left out when it isn't. Older drawings' dimensions have none and look
//! as before; nothing is rewritten. The last release can't read the key, so it warns about the newer
//! format number, sets aside only the jogged dimensions and the control frames and datums that sit on
//! them, keeps them through a save, and opens the rest.
