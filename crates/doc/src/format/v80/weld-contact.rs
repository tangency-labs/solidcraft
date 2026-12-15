//! Save which run of its two faces a weld lies along, where the faces meet in more than one (a
//! wall's edge crossing a hole in the face it stands on): `contact`, `[place, runs]`, its place
//! among those runs counted from 0 and how many runs there were. A weld whose faces no longer meet
//! in that many runs is refused rather than moved onto another run. A weld on faces that meet once
//! saves no `contact`, and older designs have none.
//! An older design loads with no `contact`: its welds on faces that meet once build as before, and
//! one on faces that meet in several runs now finds no joint (refused, no bead) where it used to
//! take the run nearest its saved pick point. The last release warns about the newer format and
//! preserves the weld data it cannot read when saving.
