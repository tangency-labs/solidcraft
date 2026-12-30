//! Save where an intermittent fillet weld's lengths start: a `start` pick, the face of a part at
//! the end of the joint they start from, chosen when the weld is first built and found again by
//! its persistent name, so the lengths keep their end through rebuilds and moves (T345). Older
//! designs have none: their lengths start at the joint's start and save it the next time they
//! build. The last release warns about the newer format and preserves the weld data it cannot
//! read when saving.
