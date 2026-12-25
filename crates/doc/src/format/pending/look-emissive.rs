//! A look of a body, face or component can save `emissive`: a `color` and a `strength` above 0, for a
//! surface that glows by itself, such as a lit LED. An older design has no such field: its looks have
//! no glow and are saved exactly as before, so no design needs a rewrite. The last release warns about
//! the newer format number and opens the design; it leaves the glow out and shows the rest of the
//! look, and a copy it saves has no glow.
