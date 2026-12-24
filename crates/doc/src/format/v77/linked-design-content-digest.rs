//! Component links save a `content-v1:` SHA-256 in `file_sha256` when the authored
//! content can be fingerprinted. A readable design without a content fingerprint
//! keeps an unprefixed SHA-256 of the whole file, as older links did. Update Links
//! can upgrade an unprefixed digest when the source's content can be fingerprinted.
//! The last release opens with a newer-format warning and keeps the digest string. Its
//! whole-file comparison reports a content fingerprint as changed.
