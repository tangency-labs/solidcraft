//! Fillets save face picks as `faces`, resolved by persistent face names on replay.
//! Missing `faces` defaults to an empty list: older designs retain their explicit edges.
//! The last release warns about the newer format and preserves fields it cannot read.
