//! Save how a weld's passes are laid: `pass_height`, each layer of passes no taller (mm), and
//! `passes_vertical`, the layers side by side instead of stacked. Older designs have neither:
//! their passes are laid as before, and a weld taller than one pass lays is laid in passes from
//! the standard. A weld without them saves neither. The last release warns about the newer
//! format and preserves the weld data it cannot read when saving.
