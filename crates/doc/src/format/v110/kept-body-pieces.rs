//! A save while a body behind one kept as it was saved is not built, as when its feature is
//! suppressed, writes `kept_pieces`: per kept body, which such bodies it holds, and which stand on
//! their own, so each comes back as it was. Older designs omit it: a piece that comes back there is
//! hidden where it lies in the kept body. No step is needed. The last release warns about the newer
//! format, opens what it can read and keeps the rest.
