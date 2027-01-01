//! A design can keep `metadata.cache_location` (#42643). The value `file` keeps the evaluated
//! model in the design file and `local` keeps it on this computer. Older designs omit the key.
//! The desktop preference and CLI `run --save` and `exec --save` default to `local`. The save commands still
//! default to `file`. The last release opens the newer format with a warning and keeps this
//! key when it saves, though it ignores the choice.
