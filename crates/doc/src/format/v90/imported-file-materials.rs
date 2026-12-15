//! A design saves the physical material a STEP import gave each body (`file_materials`, by body
//! name, #25169): while a body's material is still that one, the colour the same file gives the
//! body shows over the material's look; a material assigned since then shows its look. Older
//! designs list none, so every assigned material shows its look over an imported colour, as
//! before. The last release opens a design that has it with a warning about the newer format and
//! shows those bodies in their material's look; it keeps the list it cannot read and saves it back
//! unchanged.
