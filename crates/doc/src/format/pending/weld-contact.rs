//! Save which run of its two faces a weld lies along, where the faces meet in more than one (a
//! wall's edge crossing a hole in the face it stands on): `contact`, its place among those runs,
//! counted from 0. A weld on faces that meet once saves no `contact`, and older designs have none.
//! The last release warns about the newer format and preserves the weld data it cannot read when
//! saving.
