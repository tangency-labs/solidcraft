//! Save a sketch dimension's tolerance (RFC 0025, §4.3): a constraint's `tolerance` (± deviations,
//! limits or an ISO 286 fit code, the same record a drawing dimension saves), its `role` (normal,
//! auxiliary or exact) and its `count` (`4×`). Older designs have none: their dimensions have no
//! tolerance, a normal role and no count, and nothing is rewritten. The last release warns about
//! the newer format number, opens what it can and keeps the fields it can't read on the
//! dimensions, writing them back when it saves.
