//! New drawing edge, face and point references store the body's BodyId and, when provided by a
//! model generator, its stable source key. Older references keep their saved producer, body name
//! and occurrence path. Prior releases warn about the higher drawing format and retain fields they
//! cannot read.
