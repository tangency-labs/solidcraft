//! A save after an edit of the features behind a body kept as it was saved writes `kept_faces`: per
//! saved face that something is on, the face of the rebuilt body it was before the edit, and its
//! frame. Older designs omit it. The last release warns about the newer format, opens what it can
//! read and keeps the rest.
