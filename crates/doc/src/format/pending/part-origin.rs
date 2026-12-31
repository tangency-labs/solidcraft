//! A component inserted from an installed parts library saves its `origin`: the library's id, name
//! and version, its author, license, repository and release tag where they are known, the file's
//! path inside the library, and the SHA-256 of the file as it was inserted. Older designs have
//! none, and their components show no source. The last release warns about the newer format number,
//! opens the design without the origins and keeps them when it saves.
