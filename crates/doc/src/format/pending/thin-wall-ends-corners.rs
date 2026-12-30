//! A thin extrude's wall saves how its free ends and its corners are shaped: `ends: round` and
//! `corners: round` on `thin`, each saved only when it isn't the default. Older designs get
//! `square` ends and `mitre` corners, the shape they always had. The last release warns and
//! preserves the new fields on save, but builds the wall with square ends and mitred corners.
