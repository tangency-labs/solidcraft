//! A drawing can keep a list of view IDs whose paper positions are locked. Older drawings have
//! no locks. An older reader warns about the newer format and preserves the unfamiliar field,
//! but cannot enforce the locks. Drawings without locks omit the list.
