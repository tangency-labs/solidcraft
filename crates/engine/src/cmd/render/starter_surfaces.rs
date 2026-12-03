//! Which built-in surface map set (`SURF-*`, assets/render/starter/materials) draws each starter
//! appearance (crates/doc's `STARTER_PACK`) in a CPU or GPU render. A wood's set is the one its
//! `future_texture_recipe` describes: the same repeat in millimetres, grain along V, and a colour
//! range whose tile mean is the appearance's colour. The stainless one is the pack's own finish whose
//! colour range holds the appearance's colour; SURF-007's range is brighter than the bead-blasted
//! aluminium appearance, so that appearance stays unlinked. The table lives here, apart from the
//! starter pack, so the pack's own file is unchanged.

/// (starter appearance id, surface id).
pub(super) const STARTER_SURFACES: &[(&str, &str)] = &[
    ("starter.wood.oak-honey", "SURF-063"),
    ("starter.wood.oak-smoked", "SURF-064"),
    ("starter.wood.walnut-dark", "SURF-065"),
    ("starter.wood.maple-light", "SURF-066"),
    ("starter.wood.cherry-warm", "SURF-067"),
    ("starter.wood.ash-pale", "SURF-068"),
    ("starter.wood.birch-cream", "SURF-069"),
    ("starter.wood.teak-golden", "SURF-070"),
    // Cross-satin: its roughness 0.39 is the nearest to the appearance's 0.36.
    ("starter.metal.stainless-soft-satin", "SURF-002"),
];

/// The starter appearances that surface `id` draws.
pub(super) fn appearances_of(id: &str) -> impl Iterator<Item = &'static str> + '_ {
    STARTER_SURFACES.iter().filter(move |(_, surface)| *surface == id).map(|(appearance, _)| *appearance)
}
