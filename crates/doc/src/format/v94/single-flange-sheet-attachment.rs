//! Old single-panel flange attachments (`sheet:<body>:F<feature>.0:top` or `bottom`)
//! can resolve against the rebuilt sheet's panel provenance. Recovery requires one bend
//! panel, one cap, a verified model name, the saved point on its exact trim and the
//! unchanged oriented plane. Ambiguous or changed faces remain lost. No saved fields change.
//! The last release opens this format with a warning and preserves what it cannot read.
