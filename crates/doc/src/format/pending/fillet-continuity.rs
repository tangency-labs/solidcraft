//! Fillet and Surface Fillet save an optional `continuity` for smooth sections independently
//! of the size specification (#11150). Existing fillets retain their previous section.
//! The last release warns about the newer format and builds the section implied by the type.
