//! A STEP Import feature can save a zero-based body index beside its STEP text, which says
//! that only that body occurrence of the text is read. A design from before has no index and
//! reads every body, as it did. The last release opens such a design with a warning about the
//! newer format, and keeps the index when it saves.
