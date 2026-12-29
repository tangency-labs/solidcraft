//! A feature pasted from a design saved before a cut body's pieces were ordered first by the faces
//! the cut made saves `least_face_ids`: the numbers of the pasted features, each with its
//! original's. It orders a body's pieces by their least face name read with the originals'
//! numbers, as its original orders them. Read with its own numbers, which can sort another way as
//! text (`F10:` before `F8:`), the copy gave a piece another piece's name. Older designs have none,
//! and their pasted features order their pieces as they did, so no step is needed. The last release
//! warns about the newer format, opens what it can read and keeps the rest: it orders such a copy's
//! pieces by the copy's own numbers.
