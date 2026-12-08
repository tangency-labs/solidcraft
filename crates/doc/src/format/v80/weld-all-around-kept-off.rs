//! Save that the user keeps a weld's all-around mark off: `all_around_kept_off`, true when a weld
//! that runs closed round its joint must not get the mark by itself. A weld without it saves no
//! `all_around_kept_off`, and older designs have none: their welds get the mark by itself when
//! they run closed, as a new weld does. The last release warns about the newer format and
//! preserves the weld data it cannot read when saving.
