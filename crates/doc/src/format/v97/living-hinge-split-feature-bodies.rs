//! `LivingHinge` adds `target_features: Vec<FeatureId>` and `Split` adds
//! `tool_body_features: Vec<FeatureId>` so both can dynamically resolve upstream features' live
//! bodies alongside their static `targets` / `tool_bodies` lists. Older designs omit these fields
//! and default them to empty, keeping static body-name selection unchanged. The last release opens
//! a design carrying these fields with a warning and preserves what it cannot read.
