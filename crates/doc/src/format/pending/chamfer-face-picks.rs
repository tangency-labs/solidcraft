//! Chamfers save face picks as `faces`, resolved by persistent face names on replay: each face's
//! boundary edges are chamfered, as a Fillet's `faces` are rounded. Missing `faces` defaults to an
//! empty list: older designs retain their explicit edges. The last release warns about the newer
//! format and preserves fields it cannot read.
