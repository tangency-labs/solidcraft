//! Align saves a From or To picked on a construction point as that point, so the bodies follow it
//! when it moves. Older designs save none and keep their result. The last release warns about the
//! newer format and keeps an Align with such a side unread, so its bodies stay where they were.
