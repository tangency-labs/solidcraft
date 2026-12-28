//! A feature may save `rules`, the names of the result rules it is made by
//! (`crates/doc/src/saved_rules.rs`): changes to what the kernel makes of the same input. A feature
//! without a rule's name, as every older design has, goes on being built as before that rule, also
//! when it is rebuilt, undone or edited, so nothing is rewritten and no saved result changes. A name
//! this build doesn't know stays as it is. The last release opens a design that has the field with a
//! warning about the newer format, shows the bodies as they were saved, keeps the field it cannot
//! read, and saves it back as it was (`crates/doc/src/newer_file.rs`); where it rebuilds the feature,
//! it builds it as it always did.
