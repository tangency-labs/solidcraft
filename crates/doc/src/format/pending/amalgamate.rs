//! Amalgamate keeps a tool's exact body records, role and face-name tables, source path,
//! configuration row identity and last-read digest. Its sketch and joint-origin seeds place those
//! saved bodies without reopening the tool file. A seed whose reference took another id, as in a
//! copied component, also keeps the name its copy's faces are known by. Every Remove role has cut
//! targets, every Add role has join targets; Remove is evaluated before Add. New bodies are not
//! yet placed. Joint origins now carry stable ids from the design's persistent counter; older
//! origins receive ids when their design opens, without moving them. Older designs have no
//! Amalgamate features and rebuild as before. The last release warns about the newer format,
//! opens what it understands and preserves the unknown feature records.
