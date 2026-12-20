//! Variable round chains carry each edge tolerance into curve-cache construction,
//! including the coupled offset put-back family. Stored fields do not change; older
//! designs rebuild with the corrected construction. The last release warns about
//! the newer format, opens what it can read and preserves the rest when saving.
