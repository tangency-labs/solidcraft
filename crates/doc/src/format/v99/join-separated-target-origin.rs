//! Model-cache bodies optionally record `separated_from`: the parent body name and the
//! joining feature that separated it through separate touching. Feature copies use this
//! provenance to extend only targets split by the source join or a later join. Older caches
//! default to no recorded separator and revised fingerprints rebuild affected results.
//! The last release opens newer designs with a warning and preserves fields it cannot read.
