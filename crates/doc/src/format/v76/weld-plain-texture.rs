//! Save a weld's process texture switched off: `plain_texture`, true when the weld shows no
//! process texture (otherwise its process's look shows). Older designs have none and show the
//! process's look; a weld with its texture on saves no `plain_texture`. The last release warns
//! about the newer format and preserves the weld data it cannot read when saving.
