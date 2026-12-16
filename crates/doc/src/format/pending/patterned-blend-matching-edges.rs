//! Patterns and mirrors that copy a fillet or a chamfer rebuild with unmatched copies skipped
//! and named in a warning, rather than retaining partial bevels on nearby edges. Only those
//! copiers get a new fingerprint salt; no JSON rewrite is needed. The last release warns about
//! the newer format, opens what it can read and preserves what it cannot read.
