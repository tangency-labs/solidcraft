//! Document-wide classification tags per parameter name (`Document.parameter_tags`) (#11978):
//! a parameter may carry multiple tags without changing its name, group, namespace or evaluated
//! value, and expressions never read this section. Designs saved before have no tags. The last
//! release opens a design saved by this build with a warning about its newer format number,
//! ignores `parameter_tags`, and preserves the unknown field on save.
