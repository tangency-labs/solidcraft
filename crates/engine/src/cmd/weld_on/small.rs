//! The nuts, weld screw, earthing parts and pins of the Weld-on Parts tool and their sizes, in millimetres.
//!
//! How the keys read: a nut has its thread `d` and `pitch`, `af` across its flats and its whole `height`; its round
//! flange (`flange_d`, `flange_h`) lies on the plate, its pilot (`pilot_d`, `pilot_h`) stands in the hole below it.
//! An earth stud stands on `foot`, `foot_h` high, with its disc `flange_d`, `flange_h` on top of that and the thread
//! above. A T-pin's shank `d` is `under` long up to the head. A cup pin's head is at its far end, inside its length.
//! The pitches are the coarse ones of ISO 261.
use super::{Group, Row, WeldKind, What};

const fn row(size: &'static str, dims: &'static [(&'static str, f64)], lengths: &'static [f64]) -> Row {
    Row { size, dims, lengths }
}

// Table 8 of ISO 13918 gives the ends, 25 to 300 or 500, and no steps: those between are proposed.
const L_25_300: &[f64] = &[25.0, 30.0, 40.0, 50.0, 60.0, 80.0, 100.0, 150.0, 200.0, 250.0, 300.0];
const L_25_500: &[f64] = &[25.0, 30.0, 40.0, 50.0, 60.0, 80.0, 100.0, 150.0, 200.0, 250.0, 300.0, 400.0, 500.0];
const L_CUP: &[f64] = &[16.0, 19.0, 23.0, 25.0, 28.0, 32.0, 38.0, 42.0, 48.0, 52.0, 58.0, 62.0, 68.0, 72.0, 80.0, 90.0, 100.0];

/// The kinds, in the order the panel lists them.
pub(crate) static KINDS: &[WeldKind] = &[
    // The three nut tables were gathered from fastener sites, not read from the standards: check them when those are
    // at hand. fasten.it gives M10 here a height of 12, under its own least one of 12.57: taken as a typing error.
    WeldKind {
        id: "nut_flanged",
        name: "Weld Nut",
        label: "Weld nut, flanged hexagon",
        standard: "ISO 21670",
        source: "fixingz.com, fasenco.com, fasteners.eu, engineeringhardware.com; not read from the standard",
        one_maker: false,
        group: Group::Nut,
        what: What::Nut,
        processes: &["23"],
        keys: &["d", "pitch", "af", "height", "flange_d", "flange_h"],
        proposed: &[],
        rows: &[
            row("M5", &[("d", 5.0), ("pitch", 0.8), ("af", 8.0), ("height", 5.0), ("flange_d", 15.5), ("flange_h", 1.7)], &[]),
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("af", 10.0), ("height", 7.0), ("flange_d", 18.5), ("flange_h", 2.0)], &[]),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("af", 13.0), ("height", 10.0), ("flange_d", 22.5), ("flange_h", 2.5)], &[]),
            row("M10", &[("d", 10.0), ("pitch", 1.5), ("af", 16.0), ("height", 13.0), ("flange_d", 26.5), ("flange_h", 3.0)], &[]),
            row("M12", &[("d", 12.0), ("pitch", 1.75), ("af", 18.0), ("height", 15.0), ("flange_d", 30.5), ("flange_h", 3.0)], &[]),
            row("M14", &[("d", 14.0), ("pitch", 2.0), ("af", 21.0), ("height", 17.0), ("flange_d", 33.5), ("flange_h", 4.0)], &[]),
            row("M16", &[("d", 16.0), ("pitch", 2.0), ("af", 24.0), ("height", 19.5), ("flange_d", 36.5), ("flange_h", 4.0)], &[]),
        ],
    },
    // M14's height: 11.4 at two sites for the 2013-12 edition, 11 at a third for the one of 1983.
    WeldKind {
        id: "nut_square",
        name: "Square Weld Nut",
        label: "Weld nut, square",
        standard: "DIN 928",
        source: "fasteners.eu, rsgfasteners.com, engineeringhardware.com; not read from the standard",
        one_maker: false,
        group: Group::Nut,
        what: What::Nut,
        processes: &["23"],
        keys: &["d", "pitch", "af", "height"],
        proposed: &[],
        rows: &[
            row("M4", &[("d", 4.0), ("pitch", 0.7), ("af", 7.0), ("height", 3.5)], &[]),
            row("M5", &[("d", 5.0), ("pitch", 0.8), ("af", 9.0), ("height", 4.2)], &[]),
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("af", 10.0), ("height", 5.0)], &[]),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("af", 14.0), ("height", 6.5)], &[]),
            row("M10", &[("d", 10.0), ("pitch", 1.5), ("af", 17.0), ("height", 8.0)], &[]),
            row("M12", &[("d", 12.0), ("pitch", 1.75), ("af", 19.0), ("height", 9.5)], &[]),
            row("M14", &[("d", 14.0), ("pitch", 2.0), ("af", 22.0), ("height", 11.4)], &[]),
            row("M16", &[("d", 16.0), ("pitch", 2.0), ("af", 24.0), ("height", 13.0)], &[]),
        ],
    },
    // The pilot's height is the sites' column h2, which they do not explain.
    WeldKind {
        id: "nut_hexagon",
        name: "Hexagon Weld Nut",
        label: "Weld nut, hexagon",
        standard: "DIN 929",
        source: "fasteners.eu, boltport.com, fastenerdata.co.uk; not read from the standard",
        one_maker: false,
        group: Group::Nut,
        what: What::Nut,
        processes: &["23"],
        keys: &["d", "pitch", "af", "height", "pilot_d", "pilot_h"],
        proposed: &[],
        rows: &[
            row("M3", &[("d", 3.0), ("pitch", 0.5), ("af", 7.5), ("height", 3.0), ("pilot_d", 4.5), ("pilot_h", 0.25)], &[]),
            row("M4", &[("d", 4.0), ("pitch", 0.7), ("af", 9.0), ("height", 3.5), ("pilot_d", 6.0), ("pilot_h", 0.35)], &[]),
            row("M5", &[("d", 5.0), ("pitch", 0.8), ("af", 10.0), ("height", 4.0), ("pilot_d", 7.0), ("pilot_h", 0.4)], &[]),
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("af", 11.0), ("height", 5.0), ("pilot_d", 8.0), ("pilot_h", 0.4)], &[]),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("af", 14.0), ("height", 6.5), ("pilot_d", 10.5), ("pilot_h", 0.5)], &[]),
            row("M10", &[("d", 10.0), ("pitch", 1.5), ("af", 17.0), ("height", 8.0), ("pilot_d", 12.5), ("pilot_h", 0.65)], &[]),
            row("M12", &[("d", 12.0), ("pitch", 1.75), ("af", 19.0), ("height", 10.0), ("pilot_d", 14.8), ("pilot_h", 0.8)], &[]),
            row("M14", &[("d", 14.0), ("pitch", 2.0), ("af", 22.0), ("height", 11.0), ("pilot_d", 16.8), ("pilot_h", 1.0)], &[]),
            row("M16", &[("d", 16.0), ("pitch", 2.0), ("af", 24.0), ("height", 13.0), ("pilot_d", 18.8), ("pilot_h", 1.0)], &[]),
        ],
    },
    WeldKind {
        id: "screw_weld",
        name: "Weld Screw",
        label: "Weld screw",
        standard: "",
        source: "no source: every size is typed",
        one_maker: false,
        group: Group::Nut,
        what: What::Screw,
        processes: &["23"],
        // `under` 0: welded on its head, the shank up. Left out or above 0: under its head, the shank through a hole.
        keys: &["d", "pitch", "head_d", "head_h", "under", "len"],
        proposed: &["under"],
        rows: &[],
    },
    // The hole is Soyer's D, a reading of its drawing.
    WeldKind {
        id: "earth_tab",
        name: "Earth Tab",
        label: "Earth tab, push-on",
        standard: "",
        source: "Taylor p. 29, Soyer F1",
        one_maker: false,
        group: Group::Earthing,
        what: What::Tab,
        processes: &["786"],
        keys: &["t", "foot_w", "foot_l", "height", "tab_w", "tab_l", "hole", "hole_at"],
        proposed: &[],
        rows: &[row(
            "6.3",
            &[("t", 0.8), ("foot_w", 8.0), ("foot_l", 9.3), ("height", 11.3), ("tab_w", 6.3), ("tab_l", 8.0), ("hole", 1.65), ("hole_at", 4.0)],
            &[],
        )],
    },
    // Foot 1.2 d, 1 high, and a disc 2 high: in no source.
    WeldKind {
        id: "earth_collar",
        name: "Earth Collar Stud",
        label: "Earth collar stud",
        standard: "IVOSTUD",
        source: "IVOSTUD 01/2021 p. 18 to 21",
        one_maker: true,
        group: Group::Earthing,
        what: What::Stud,
        processes: &["784"],
        keys: &["d", "pitch", "foot", "foot_h", "flange_d", "flange_h"],
        proposed: &["foot", "foot_h", "flange_h"],
        rows: &[
            row("M6x17.5", &[("d", 6.0), ("pitch", 1.0), ("foot", 7.2), ("foot_h", 1.0), ("flange_d", 14.0), ("flange_h", 2.0)], &[17.5]),
            row("M6x18", &[("d", 6.0), ("pitch", 1.0), ("foot", 7.2), ("foot_h", 1.0), ("flange_d", 12.0), ("flange_h", 2.0)], &[18.0]),
            row("M6x19.8", &[("d", 6.0), ("pitch", 1.0), ("foot", 7.2), ("foot_h", 1.0), ("flange_d", 12.0), ("flange_h", 2.0)], &[19.8]),
            row("M6x24", &[("d", 6.0), ("pitch", 1.0), ("foot", 7.2), ("foot_h", 1.0), ("flange_d", 12.0), ("flange_h", 2.0)], &[24.0]),
            row("M8x20.5", &[("d", 8.0), ("pitch", 1.25), ("foot", 9.6), ("foot_h", 1.0), ("flange_d", 14.0), ("flange_h", 2.0)], &[20.5]),
            row("M8x21", &[("d", 8.0), ("pitch", 1.25), ("foot", 9.6), ("foot_h", 1.0), ("flange_d", 15.0), ("flange_h", 2.0)], &[21.0]),
            row("M8x25", &[("d", 8.0), ("pitch", 1.25), ("foot", 9.6), ("foot_h", 1.0), ("flange_d", 14.0), ("flange_h", 2.0)], &[25.0]),
        ],
    },
    WeldKind {
        id: "earth_flange",
        name: "Large Flange Stud",
        label: "Large flange stud",
        standard: "IVOSTUD",
        source: "IVOSTUD 01/2021 p. 22 to 26",
        one_maker: true,
        group: Group::Earthing,
        what: What::Stud,
        processes: &["784"],
        keys: &["d", "pitch", "foot", "foot_h", "flange_d", "flange_h"],
        proposed: &["foot", "foot_h", "flange_h"],
        rows: &[
            row("M6x14 disc 13", &[("d", 6.0), ("pitch", 1.0), ("foot", 7.2), ("foot_h", 1.0), ("flange_d", 13.0), ("flange_h", 2.0)], &[14.0]),
            row("M6x17 disc 13", &[("d", 6.0), ("pitch", 1.0), ("foot", 7.2), ("foot_h", 1.0), ("flange_d", 13.0), ("flange_h", 2.0)], &[17.0]),
            row("M6x17 disc 21", &[("d", 6.0), ("pitch", 1.0), ("foot", 7.2), ("foot_h", 1.0), ("flange_d", 21.0), ("flange_h", 2.0)], &[17.0]),
            row("M6x18.5 disc 13", &[("d", 6.0), ("pitch", 1.0), ("foot", 7.2), ("foot_h", 1.0), ("flange_d", 13.0), ("flange_h", 2.0)], &[18.5]),
            row("M6x19 disc 13", &[("d", 6.0), ("pitch", 1.0), ("foot", 7.2), ("foot_h", 1.0), ("flange_d", 13.0), ("flange_h", 2.0)], &[19.0]),
            row("M6x21 disc 13", &[("d", 6.0), ("pitch", 1.0), ("foot", 7.2), ("foot_h", 1.0), ("flange_d", 13.0), ("flange_h", 2.0)], &[21.0]),
            row("M6x21 disc 21", &[("d", 6.0), ("pitch", 1.0), ("foot", 7.2), ("foot_h", 1.0), ("flange_d", 21.0), ("flange_h", 2.0)], &[21.0]),
            row("M8x22 disc 14", &[("d", 8.0), ("pitch", 1.25), ("foot", 9.6), ("foot_h", 1.0), ("flange_d", 14.0), ("flange_h", 2.0)], &[22.0]),
        ],
    },
    // The head's height is the whole height less the shank's: 4 - 3, 4.15 - 3, 5.4 - 4.35, 10 - 8.2.
    WeldKind {
        id: "pin_t",
        name: "T-Pin",
        label: "T-pin",
        standard: "",
        source: "Nelson 01/2025 p. 85, IVOSTUD 01/2021 p. 17",
        one_maker: false,
        group: Group::Pin,
        what: What::Pin,
        processes: &["784"],
        keys: &["d", "under", "head_d", "head_h"],
        proposed: &[],
        rows: &[
            row("3x4", &[("d", 3.0), ("under", 3.0), ("head_d", 5.05), ("head_h", 1.0)], &[]),
            row("3x4.15", &[("d", 3.0), ("under", 3.0), ("head_d", 5.05), ("head_h", 1.15)], &[]),
            row("3x5.4", &[("d", 3.0), ("under", 4.35), ("head_d", 5.05), ("head_h", 1.05)], &[]),
            row("5x10", &[("d", 5.0), ("under", 8.2), ("head_d", 9.0), ("head_h", 1.8)], &[]),
        ],
    },
    WeldKind {
        id: "pin_insulation",
        name: "Insulation Pin ND",
        label: "Insulation pin",
        standard: "ISO 13918 ND",
        source: "ISO 13918:2017 Table 8",
        one_maker: false,
        group: Group::Pin,
        what: What::Pin,
        processes: &["783"],
        keys: &["d"],
        proposed: &[],
        rows: &[row("3", &[("d", 3.0)], L_25_300), row("4", &[("d", 4.0)], L_25_500), row("5", &[("d", 5.0)], L_25_500)],
    },
    WeldKind {
        id: "pin_cup",
        name: "Cup Head Pin",
        label: "Insulation pin with cup head",
        standard: "Taylor",
        source: "Taylor, capacitor discharge studs, p. 28",
        one_maker: true,
        group: Group::Pin,
        what: What::Pin,
        processes: &["786"],
        keys: &["d", "head_d", "head_h"],
        proposed: &["head_h"],
        rows: &[row("2.7", &[("d", 2.7), ("head_d", 30.0), ("head_h", 0.4)], L_CUP)],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn dim(id: &str, size: &str, key: &str) -> f64 {
        let k = KINDS.iter().find(|k| k.id == id).unwrap();
        let r = k.rows.iter().find(|r| r.size == size).unwrap();
        r.dims.iter().find(|(name, _)| *name == key).unwrap().1
    }

    /// Ten kinds; each size once, with all its kind's keys, every figure above zero, its lengths rising.
    #[test]
    fn weld_on_small_tables_are_whole_w904() {
        assert_eq!(KINDS.len(), 10);
        for k in KINDS {
            assert!(k.proposed.iter().all(|p| k.keys.contains(p)), "{}", k.id);
            for (j, r) in k.rows.iter().enumerate() {
                assert!(k.rows[..j].iter().all(|other| other.size != r.size), "{} {} twice", k.id, r.size);
                assert_eq!(r.dims.iter().map(|(key, _)| *key).collect::<Vec<_>>(), k.keys, "{} {}", k.id, r.size);
                assert!(r.dims.iter().all(|(_, v)| *v > 0.0), "{} {}", k.id, r.size);
                assert!(r.lengths.windows(2).all(|w| w[0] < w[1]), "{} {}", k.id, r.size);
            }
        }
    }

    /// M8 flanged: flange 22.5; the 5 mm T-pin stands 8.2 + 1.8 = 10 high; an M8 earth stud's foot is 1.2 x 8 = 9.6.
    #[test]
    fn weld_on_small_sizes_are_their_sources_w904() {
        assert_eq!(dim("nut_flanged", "M8", "flange_d"), 22.5);
        assert!((dim("pin_t", "5x10", "under") + dim("pin_t", "5x10", "head_h") - 10.0).abs() < 1e-9);
        assert_eq!(dim("earth_flange", "M8x22 disc 14", "foot"), 9.6);
    }
}
