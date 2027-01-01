//! A look of a body, face or component can save `emissive`: a `color` and a `strength` above 0, for a
//! surface that glows by itself, such as a lit LED. An older design has no such field: its looks have
//! no glow and are saved exactly as before, so no design needs a rewrite. The last release opens such
//! a design with a warning that names the glow, shows the rest of the look, and keeps the glow when it
//! saves.
