//! Midsurface may save `"bridge_root_fillets": true` (#34068): walls joined by a root fillet are
//! carried to the sharp corner behind it, where their sheets meet. New midsurfaces save it. A design
//! saved before it has no `bridge_root_fillets`, and each wall's sheet there ends at its fillet, as it
//! always did, so the offsets, thickens and other steps made from its sheets keep their sheets and
//! sides. The last release opens a design that has it with a warning about the newer format number,
//! keeps the field it doesn't read, and ends the sheets at the fillets.
