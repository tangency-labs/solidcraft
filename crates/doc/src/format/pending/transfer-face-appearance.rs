//! A new Stitch with appearance transfer keeps the exact source face names. Separate
//! rectangular body patterns remember whether new instances take the seed's face paint.
//! A missing feature flag keeps legacy names and copy behaviour. Face paint a feature carries
//! over is marked `name_only`: it stays with the face's name and waits while no face has it.
//! Paint without the mark also finds its face by its point, as before. The last release opens
//! newer files with a warning and preserves unknown fields when saving.
