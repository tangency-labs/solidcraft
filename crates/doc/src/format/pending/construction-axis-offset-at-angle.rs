//! A construction axis may be saved as `offset` (parallel to a reference axis, moved by two
//! distances) or `at_angle` (crossing a reference axis at an angle), each with its references,
//! its expressions and, for an edge or face, which way the axis pointed when it was picked and the
//! names of the ends or flat face that told it.
//! Older designs have neither and open unchanged. The last release warns about the newer format
//! number, cannot build such an axis or what is built on it, and keeps both in the file.
