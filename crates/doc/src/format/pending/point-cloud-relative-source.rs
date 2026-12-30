//! A point cloud's `source`, the file it is read from again, is saved relative to the design's
//! folder where the two share a root (`scans/room.e57`), as a link's path is, so that a design
//! that is passed on doesn't name its author's folders (#44829). Older designs hold the whole
//! path, which is still read; nothing is rewritten, and their next save makes it relative. The
//! last release warns about the newer format number and opens the design with its points; it takes
//! a relative path from its working folder, so reloading the cloud there may not find the file,
//! and it keeps the path as it is when it saves the design in another folder.
