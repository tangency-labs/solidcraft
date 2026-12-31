//! A measurement of a temporarily unavailable body can carry `deferred`, its source feature,
//! body name and occurrence path inside a link. The outer item identifies the import and its
//! placement. Older designs have no deferred items. The last release warns about the newer
//! format, opens what it can read and keeps the unknown fields when saving.
