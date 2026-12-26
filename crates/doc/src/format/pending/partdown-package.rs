//! Opt-in version 2 design containers save Partdown 3 text, linked source
//! modules, binary assets and pinned Interspace contracts. Version 1 and plain
//! JSON keep their existing records and need no migration. The previous
//! release cannot open a source package because it has no `document.json`.
//! The container version guards this transition independently of the JSON
//! format number. No source or contract bytes are serialized to JSON.
