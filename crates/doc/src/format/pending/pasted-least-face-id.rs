//! A paste that copies a feature of a design saved before a cut body's pieces were ordered first
//! by the faces the cut made saves `least_face_id` on each feature it makes: the number of the
//! feature it is a copy of. A copy that keeps the older order reads its pieces' face names with
//! those numbers, as its original reads them. Read with its own numbers, which can sort another
//! way as text (`F10:` before `F8:`), the copy gave a piece another piece's name. Older designs
//! have none, and their pasted features order their pieces as they did, so no step is needed. The
//! last release warns about the newer format, opens what it can read and keeps the rest: it orders
//! such a copy's pieces by the copy's own numbers.
