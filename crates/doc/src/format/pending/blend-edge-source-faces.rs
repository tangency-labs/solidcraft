//! Fillet, Chamfer and Dogbone picks beside a merged face save the edge's original source
//! face pair when exact history identifies it uniquely, rather than the merged face's name.
//! Older edge names remain readable. A pick already saved with only the merged face's name
//! retains that name; its lost source identity cannot be invented from a later, edited body.
//! The last release opens these designs with a newer-format warning and preserves unknown
//! data. It reads the same edge-name grammar but may ask for a source-named edge again at a merge.
