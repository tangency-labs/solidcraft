//! The nuts, weld screw, earthing parts, pins, bosses and plates of the Weld-on Parts tool and their sizes, in millimetres.
//!
//! How the keys read: a nut has its thread `d` and `pitch`, `af` across its flats and its whole `height`; its round
//! flange (`flange_d`, `flange_h`) lies on the plate, its pilot (`pilot_d`, `pilot_h`) stands in the hole below it,
//! inside the `height` of a hexagon nut and below that of a round one, as their tables measure it. An oval flange is
//! `flange_l` over its two round ends, arcs about its middle, and `flange_w` over its straight sides, with a barrel `od` wide.
//! An earth stud stands on `foot`, `foot_h` high, with its disc `flange_d`, `flange_h` on top of that and the thread
//! above. An earth tab's `foot_l` and `height` are over all, its bend is `r` wide inside, `tip` is cut off both corners of
//! its end, and it is welded `weld_at` from the foot's free end; of the leaning one `foot_l` is the flat foot. A T-pin's
//! shank `d` is `under` long up to the head. A cup pin's head is at its far end, inside its length.
//! A closed nut's thread, like a boss's, is `bore_l` deep. A plate is `plate_l` by `width` and `t` thick, its two bosses, `boss_d` wide
//! and `boss_h` high above it, `apart` from each other. A nut of plate and a plate with four threads have their thread in the plate itself,
//! `corner_r` the radius of its corners; the four are `holes_apart` both ways. A corner nut's `foot_l` and `height` are over all, as a tab's.
//! The pitches are the coarse ones of ISO 261 where the size does not name another.
use super::{COPPER_PLATED, Group, Row, STEELS, STEELS_OR_PLATED, WeldKind, What};

const fn row(size: &'static str, dims: &'static [(&'static str, f64)], lengths: &'static [f64]) -> Row {
    Row { size, dims, lengths }
}

// Table 8 of ISO 13918 gives the ends, 25 to 300 or 500, and no steps: those between are proposed.
const L_25_300: &[f64] = &[25.0, 30.0, 40.0, 50.0, 60.0, 80.0, 100.0, 150.0, 200.0, 250.0, 300.0];
const L_25_500: &[f64] = &[25.0, 30.0, 40.0, 50.0, 60.0, 80.0, 100.0, 150.0, 200.0, 250.0, 300.0, 400.0, 500.0];
// What two makers or more list.
const L_NAIL_2: &[f64] = &[20.0, 25.0, 30.0, 40.0, 50.0, 60.0, 65.0, 70.0, 80.0, 85.0, 90.0, 100.0];
// (one maker gives its ends only)
const L_NAIL_25: &[f64] = &[15.0, 100.0];
const L_NAIL_26: &[f64] = &[20.0, 30.0, 50.0, 60.0, 100.0];
const L_NAIL_3: &[f64] = &[20.0, 25.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0, 100.0, 110.0, 120.0, 130.0, 140.0, 150.0];
const L_CUP_2: &[f64] = &[19.1, 25.4, 28.6, 38.1, 47.6, 54.0];
const L_CUP_38: &[f64] = &[9.5, 12.7, 19.1, 22.2, 25.4, 28.6, 34.9, 38.1, 41.3, 47.6, 50.8, 54.0, 63.5, 73.0, 76.2, 89.9, 101.6, 152.4];
const L_CUP: &[f64] =
    &[14.5, 19.0, 22.2, 25.4, 28.5, 31.7, 38.0, 41.0, 47.6, 50.0, 54.0, 60.5, 64.0, 72.0, 76.0, 78.0, 89.0, 101.6, 105.0, 114.3, 139.7, 152.4];
const L_CUP_30: &[f64] = &[19.0, 22.2, 25.4, 28.5, 31.7, 38.0, 41.0, 47.6, 54.0, 76.0, 89.0, 101.6, 114.3, 139.7, 152.4];
const L_SCREW: &[f64] = &[16.0, 20.0, 25.0, 30.0, 35.0, 40.0, 50.0];

const TAB_KEYS: &[&str] = &["t", "foot_w", "foot_l", "height", "tab_w", "tab_l", "hole", "hole_at", "r", "tip", "weld_at"];
const TAB_METALS: &[&str] = &[COPPER_PLATED, "Stainless Steel", "Aluminum", "Brass", "Steel"];

/// The kinds, in the order the panel lists them.
pub(crate) static KINDS: &[WeldKind] = &[
    // The fine threads of this nut and of the two after it are cut in the body of the coarse one.
    WeldKind {
        id: "nut_flanged",
        name: "Weld Nut",
        label: "Weld nut, flanged hexagon",
        standard: "ISO 21670",
        source: "ISO 21670:2014, as GOST ISO 21670-2015",
        one_maker: false,
        group: Group::Nut,
        what: What::Nut,
        processes: &["23"],
        materials: STEELS,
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
            row("M8x1", &[("d", 8.0), ("pitch", 1.0), ("af", 13.0), ("height", 10.0), ("flange_d", 22.5), ("flange_h", 2.5)], &[]),
            row("M10x1.25", &[("d", 10.0), ("pitch", 1.25), ("af", 16.0), ("height", 13.0), ("flange_d", 26.5), ("flange_h", 3.0)], &[]),
            row("M10x1", &[("d", 10.0), ("pitch", 1.0), ("af", 16.0), ("height", 13.0), ("flange_d", 26.5), ("flange_h", 3.0)], &[]),
            row("M12x1.5", &[("d", 12.0), ("pitch", 1.5), ("af", 18.0), ("height", 15.0), ("flange_d", 30.5), ("flange_h", 3.0)], &[]),
            row("M12x1.25", &[("d", 12.0), ("pitch", 1.25), ("af", 18.0), ("height", 15.0), ("flange_d", 30.5), ("flange_h", 3.0)], &[]),
            row("M14x1.5", &[("d", 14.0), ("pitch", 1.5), ("af", 21.0), ("height", 17.0), ("flange_d", 33.5), ("flange_h", 4.0)], &[]),
            row("M16x1.5", &[("d", 16.0), ("pitch", 1.5), ("af", 24.0), ("height", 19.5), ("flange_d", 36.5), ("flange_h", 4.0)], &[]),
        ],
    },
    // M14's height is 11 in the edition of 2013 too: the 11.4 some dealers give is that of QC/T 863.
    WeldKind {
        id: "nut_square",
        name: "Square Weld Nut",
        label: "Weld nut, square",
        standard: "DIN 928",
        source: "dealers' tables; not read from the standard",
        one_maker: false,
        group: Group::Nut,
        what: What::Nut,
        processes: &["23"],
        materials: STEELS,
        keys: &["d", "pitch", "af", "height"],
        proposed: &[],
        rows: &[
            row("M4", &[("d", 4.0), ("pitch", 0.7), ("af", 7.0), ("height", 3.5)], &[]),
            row("M5", &[("d", 5.0), ("pitch", 0.8), ("af", 9.0), ("height", 4.2)], &[]),
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("af", 10.0), ("height", 5.0)], &[]),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("af", 14.0), ("height", 6.5)], &[]),
            row("M10", &[("d", 10.0), ("pitch", 1.5), ("af", 17.0), ("height", 8.0)], &[]),
            row("M12", &[("d", 12.0), ("pitch", 1.75), ("af", 19.0), ("height", 9.5)], &[]),
            row("M14", &[("d", 14.0), ("pitch", 2.0), ("af", 22.0), ("height", 11.0)], &[]),
            row("M16", &[("d", 16.0), ("pitch", 2.0), ("af", 24.0), ("height", 13.0)], &[]),
            row("M8x1", &[("d", 8.0), ("pitch", 1.0), ("af", 14.0), ("height", 6.5)], &[]),
            row("M10x1.25", &[("d", 10.0), ("pitch", 1.25), ("af", 17.0), ("height", 8.0)], &[]),
            row("M10x1", &[("d", 10.0), ("pitch", 1.0), ("af", 17.0), ("height", 8.0)], &[]),
            row("M12x1.5", &[("d", 12.0), ("pitch", 1.5), ("af", 19.0), ("height", 9.5)], &[]),
            row("M12x1.25", &[("d", 12.0), ("pitch", 1.25), ("af", 19.0), ("height", 9.5)], &[]),
            row("M14x1.5", &[("d", 14.0), ("pitch", 1.5), ("af", 22.0), ("height", 11.0)], &[]),
            row("M16x1.5", &[("d", 16.0), ("pitch", 1.5), ("af", 24.0), ("height", 13.0)], &[]),
        ],
    },
    // The pilot's height is h1 of GOST R 58799 (DIN 929 modified) and IS 8856. (h2 is the projections, which melt.)
    WeldKind {
        id: "nut_hexagon",
        name: "Hexagon Weld Nut",
        label: "Weld nut, hexagon",
        standard: "DIN 929",
        source: "DIN 929 as in GOST R 58799-2020 and IS 8856:1991",
        one_maker: false,
        group: Group::Nut,
        what: What::Nut,
        processes: &["23"],
        materials: STEELS,
        keys: &["d", "pitch", "af", "height", "pilot_d", "pilot_h"],
        proposed: &[],
        rows: &[
            row("M3", &[("d", 3.0), ("pitch", 0.5), ("af", 7.5), ("height", 3.0), ("pilot_d", 4.5), ("pilot_h", 0.55)], &[]),
            row("M4", &[("d", 4.0), ("pitch", 0.7), ("af", 9.0), ("height", 3.5), ("pilot_d", 6.0), ("pilot_h", 0.65)], &[]),
            row("M5", &[("d", 5.0), ("pitch", 0.8), ("af", 10.0), ("height", 4.0), ("pilot_d", 7.0), ("pilot_h", 0.7)], &[]),
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("af", 11.0), ("height", 5.0), ("pilot_d", 8.0), ("pilot_h", 0.75)], &[]),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("af", 14.0), ("height", 6.5), ("pilot_d", 10.5), ("pilot_h", 0.9)], &[]),
            row("M10", &[("d", 10.0), ("pitch", 1.5), ("af", 17.0), ("height", 8.0), ("pilot_d", 12.5), ("pilot_h", 1.15)], &[]),
            row("M12", &[("d", 12.0), ("pitch", 1.75), ("af", 19.0), ("height", 10.0), ("pilot_d", 14.8), ("pilot_h", 1.4)], &[]),
            row("M14", &[("d", 14.0), ("pitch", 2.0), ("af", 22.0), ("height", 11.0), ("pilot_d", 16.8), ("pilot_h", 1.8)], &[]),
            row("M16", &[("d", 16.0), ("pitch", 2.0), ("af", 24.0), ("height", 13.0), ("pilot_d", 18.8), ("pilot_h", 1.8)], &[]),
            row("M8x1", &[("d", 8.0), ("pitch", 1.0), ("af", 14.0), ("height", 6.5), ("pilot_d", 10.5), ("pilot_h", 0.9)], &[]),
            row("M10x1.25", &[("d", 10.0), ("pitch", 1.25), ("af", 17.0), ("height", 8.0), ("pilot_d", 12.5), ("pilot_h", 1.15)], &[]),
            row("M10x1", &[("d", 10.0), ("pitch", 1.0), ("af", 17.0), ("height", 8.0), ("pilot_d", 12.5), ("pilot_h", 1.15)], &[]),
            row("M12x1.5", &[("d", 12.0), ("pitch", 1.5), ("af", 19.0), ("height", 10.0), ("pilot_d", 14.8), ("pilot_h", 1.4)], &[]),
            row("M12x1.25", &[("d", 12.0), ("pitch", 1.25), ("af", 19.0), ("height", 10.0), ("pilot_d", 14.8), ("pilot_h", 1.4)], &[]),
            row("M14x1.5", &[("d", 14.0), ("pitch", 1.5), ("af", 22.0), ("height", 11.0), ("pilot_d", 16.8), ("pilot_h", 1.8)], &[]),
            row("M16x1.5", &[("d", 16.0), ("pitch", 1.5), ("af", 24.0), ("height", 13.0), ("pilot_d", 18.8), ("pilot_h", 1.8)], &[]),
        ],
    },
    // Its three projections melt: drawn as a plain disc with a pilot, whose height is the greatest given.
    WeldKind {
        id: "nut_round",
        name: "Round Weld Nut",
        label: "Weld nut, round",
        standard: "",
        source: "nut catalogue",
        one_maker: true,
        group: Group::Nut,
        what: What::Nut,
        processes: &["23"],
        materials: &[COPPER_PLATED, "Stainless Steel"],
        keys: &["d", "pitch", "od", "height", "pilot_d", "pilot_h"],
        proposed: &[],
        rows: &[
            row("M3", &[("d", 3.0), ("pitch", 0.5), ("od", 7.82), ("height", 1.49), ("pilot_d", 4.36), ("pilot_h", 0.77)], &[]),
            row("M4", &[("d", 4.0), ("pitch", 0.7), ("od", 9.42), ("height", 2.58), ("pilot_d", 5.5), ("pilot_h", 0.77)], &[]),
            row("M5", &[("d", 5.0), ("pitch", 0.8), ("od", 11.17), ("height", 3.78), ("pilot_d", 6.32), ("pilot_h", 0.77)], &[]),
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("od", 13.25), ("height", 4.56), ("pilot_d", 8.01), ("pilot_h", 1.22)], &[]),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("od", 14.6), ("height", 6.6), ("pilot_d", 9.45), ("pilot_h", 1.27)], &[]),
            row("M10", &[("d", 10.0), ("pitch", 1.5), ("od", 16.5), ("height", 8.1), ("pilot_d", 11.45), ("pilot_h", 1.27)], &[]),
        ],
    },
    // The figures are one maker's; another's stainless nut has them within its limits but for M8's height (10.5 at
    // least) and M10's flange (1.8 at most). Its two projections, four from M8 on, melt: not drawn. The sizes named by their
    // flange are other makers', one each.
    WeldKind {
        id: "nut_flange_oval",
        name: "Oval Flange Weld Nut",
        label: "Weld nut, oval flange",
        standard: "",
        source: "makers' data sheet",
        one_maker: true,
        group: Group::Nut,
        what: What::Nut,
        processes: &["23"],
        materials: STEELS,
        keys: &["d", "pitch", "od", "height", "flange_l", "flange_w", "flange_h"],
        proposed: &[],
        rows: &[
            row("M3", &[("d", 3.0), ("pitch", 0.5), ("od", 4.2), ("height", 5.0), ("flange_l", 17.0), ("flange_w", 9.0), ("flange_h", 0.7)], &[]),
            row("M4", &[("d", 4.0), ("pitch", 0.7), ("od", 5.0), ("height", 6.0), ("flange_l", 17.0), ("flange_w", 9.0), ("flange_h", 0.9)], &[]),
            row("M5", &[("d", 5.0), ("pitch", 0.8), ("od", 6.4), ("height", 7.5), ("flange_l", 19.0), ("flange_w", 11.0), ("flange_h", 1.2)], &[]),
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("od", 7.7), ("height", 8.5), ("flange_l", 22.0), ("flange_w", 14.0), ("flange_h", 1.45)], &[]),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("od", 10.1), ("height", 10.0), ("flange_l", 26.0), ("flange_w", 18.0), ("flange_h", 1.8)], &[]),
            row(
                "M10",
                &[("d", 10.0), ("pitch", 1.5), ("od", 11.9), ("height", 10.5), ("flange_l", 26.0), ("flange_w", 18.0), ("flange_h", 1.9)],
                &[],
            ),
            row(
                "M12",
                &[("d", 12.0), ("pitch", 1.75), ("od", 14.3), ("height", 12.5), ("flange_l", 29.0), ("flange_w", 20.5), ("flange_h", 2.2)],
                &[],
            ),
            row(
                "M6 flange 19",
                &[("d", 6.0), ("pitch", 1.0), ("od", 7.3), ("height", 7.8), ("flange_l", 18.9), ("flange_w", 11.0), ("flange_h", 1.0)],
                &[],
            ),
            row(
                "M8 flange 22",
                &[("d", 8.0), ("pitch", 1.25), ("od", 9.6), ("height", 8.5), ("flange_l", 22.0), ("flange_w", 14.0), ("flange_h", 1.45)],
                &[],
            ),
            row(
                "M4 flange 18",
                &[("d", 4.0), ("pitch", 0.7), ("od", 6.2), ("height", 5.4), ("flange_l", 18.0), ("flange_w", 9.0), ("flange_h", 1.6)],
                &[],
            ),
            row(
                "M5 flange 18",
                &[("d", 5.0), ("pitch", 0.8), ("od", 6.2), ("height", 5.4), ("flange_l", 18.0), ("flange_w", 10.0), ("flange_h", 1.6)],
                &[],
            ),
            row(
                "M6 flange 21",
                &[("d", 6.0), ("pitch", 1.0), ("od", 8.0), ("height", 6.0), ("flange_l", 21.0), ("flange_w", 12.0), ("flange_h", 1.8)],
                &[],
            ),
            row(
                "M8 flange 23",
                &[("d", 8.0), ("pitch", 1.25), ("od", 9.5), ("height", 8.7), ("flange_l", 23.0), ("flange_w", 14.0), ("flange_h", 2.2)],
                &[],
            ),
            row(
                "M10 flange 30",
                &[("d", 10.0), ("pitch", 1.5), ("od", 12.7), ("height", 10.3), ("flange_l", 30.0), ("flange_w", 19.0), ("flange_h", 2.3)],
                &[],
            ),
            // (named by their barrel, read as above the flange; these have no projections)
            row(
                "M5 barrel 8",
                &[("d", 5.0), ("pitch", 0.8), ("od", 6.2), ("height", 8.9), ("flange_l", 19.1), ("flange_w", 12.7), ("flange_h", 1.0)],
                &[],
            ),
            row(
                "M6 barrel 8",
                &[("d", 6.0), ("pitch", 1.0), ("od", 7.7), ("height", 9.1), ("flange_l", 19.1), ("flange_w", 12.7), ("flange_h", 1.2)],
                &[],
            ),
            row(
                "M6 barrel 11",
                &[("d", 6.0), ("pitch", 1.0), ("od", 7.7), ("height", 12.3), ("flange_l", 19.1), ("flange_w", 12.7), ("flange_h", 1.2)],
                &[],
            ),
            row(
                "M6 barrel 14",
                &[("d", 6.0), ("pitch", 1.0), ("od", 7.7), ("height", 15.5), ("flange_l", 19.1), ("flange_w", 12.7), ("flange_h", 1.2)],
                &[],
            ),
            row(
                "M8 barrel 10",
                &[("d", 8.0), ("pitch", 1.25), ("od", 9.5), ("height", 10.9), ("flange_l", 22.2), ("flange_w", 14.3), ("flange_h", 1.4)],
                &[],
            ),
            row(
                "M8 barrel 16",
                &[("d", 8.0), ("pitch", 1.25), ("od", 9.5), ("height", 17.3), ("flange_l", 22.2), ("flange_w", 14.3), ("flange_h", 1.4)],
                &[],
            ),
            row(
                "M10 barrel 11",
                &[("d", 10.0), ("pitch", 1.5), ("od", 11.5), ("height", 12.7), ("flange_l", 25.4), ("flange_w", 15.9), ("flange_h", 1.6)],
                &[],
            ),
        ],
    },
    // The greatest sizes the sheet allows, the flange's height its middle one. Three projections melt.
    WeldKind {
        id: "nut_round_collar",
        name: "Collar Weld Nut",
        label: "Weld nut, round flange with a collar",
        standard: "",
        source: "maker's data sheet",
        one_maker: true,
        group: Group::Nut,
        what: What::Nut,
        processes: &["23"],
        materials: &["Steel"],
        keys: &["d", "pitch", "od", "height", "flange_d", "flange_h"],
        proposed: &[],
        rows: &[
            row("M5", &[("d", 5.0), ("pitch", 0.8), ("od", 9.0), ("height", 6.0), ("flange_d", 19.0), ("flange_h", 3.25)], &[]),
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("od", 10.0), ("height", 7.0), ("flange_d", 19.0), ("flange_h", 4.25)], &[]),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("od", 12.5), ("height", 10.0), ("flange_d", 22.5), ("flange_h", 6.25)], &[]),
            row("M10", &[("d", 10.0), ("pitch", 1.5), ("od", 14.5), ("height", 13.0), ("flange_d", 26.5), ("flange_h", 7.25)], &[]),
            row("M12", &[("d", 12.0), ("pitch", 1.75), ("od", 17.5), ("height", 15.0), ("flange_d", 30.0), ("flange_h", 7.75)], &[]),
            row("M14", &[("d", 14.0), ("pitch", 2.0), ("od", 20.5), ("height", 17.0), ("flange_d", 33.5), ("flange_h", 8.25)], &[]),
            row("M16", &[("d", 16.0), ("pitch", 2.0), ("od", 23.5), ("height", 19.55), ("flange_d", 36.5), ("flange_h", 9.5)], &[]),
        ],
    },
    // As high as the sheet allows, its thread (`bore_l`) as deep as it asks at least. A ring under the flange melts: drawn as spots, as
    // the other nuts' projections.
    WeldKind {
        id: "nut_closed",
        name: "Closed Weld Nut",
        label: "Weld nut, closed, with flange",
        standard: "",
        source: "maker's data sheet",
        one_maker: true,
        group: Group::Nut,
        what: What::Nut,
        processes: &["23"],
        materials: &["Steel"],
        keys: &["d", "pitch", "od", "height", "flange_d", "flange_h", "bore_l"],
        proposed: &[],
        rows: &[
            row("M3.5", &[("d", 3.5), ("pitch", 0.6), ("od", 5.3), ("height", 10.7), ("flange_d", 11.5), ("flange_h", 1.9), ("bore_l", 4.8)], &[]),
            row("M4", &[("d", 4.0), ("pitch", 0.7), ("od", 6.3), ("height", 14.0), ("flange_d", 11.5), ("flange_h", 1.9), ("bore_l", 6.35)], &[]),
            row("M5", &[("d", 5.0), ("pitch", 0.8), ("od", 7.1), ("height", 17.0), ("flange_d", 15.0), ("flange_h", 2.5), ("bore_l", 9.5)], &[]),
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("od", 9.0), ("height", 23.4), ("flange_d", 20.4), ("flange_h", 3.1), ("bore_l", 12.7)], &[]),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("od", 11.3), ("height", 25.0), ("flange_d", 23.0), ("flange_h", 3.8), ("bore_l", 14.3)], &[]),
        ],
    },
    // The barrel's height is read as above the flange, and named by it where a thread has more than one: `height` is both together. The
    // stainless M6 has a flange of 19 x 1.3.
    WeldKind {
        id: "nut_barrel_round",
        name: "Barrel Weld Nut",
        label: "Weld nut, round flange with a long barrel",
        standard: "",
        source: "hardware catalogue",
        one_maker: true,
        group: Group::Nut,
        what: What::Nut,
        processes: &["21"],
        materials: STEELS,
        keys: &["d", "pitch", "od", "height", "flange_d", "flange_h"],
        proposed: &[],
        rows: &[
            row("M4", &[("d", 4.0), ("pitch", 0.7), ("od", 5.3), ("height", 7.1), ("flange_d", 18.0), ("flange_h", 0.8)], &[]),
            row("M5", &[("d", 5.0), ("pitch", 0.8), ("od", 6.2), ("height", 8.9), ("flange_d", 19.1), ("flange_h", 1.0)], &[]),
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("od", 7.7), ("height", 9.1), ("flange_d", 19.1), ("flange_h", 1.2)], &[]),
            row("M6 barrel 11", &[("d", 6.0), ("pitch", 1.0), ("od", 7.7), ("height", 12.3), ("flange_d", 19.1), ("flange_h", 1.2)], &[]),
            row("M6 barrel 14", &[("d", 6.0), ("pitch", 1.0), ("od", 7.7), ("height", 15.5), ("flange_d", 19.1), ("flange_h", 1.2)], &[]),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("od", 9.4), ("height", 10.9), ("flange_d", 22.2), ("flange_h", 1.4)], &[]),
            row("M8 barrel 16", &[("d", 8.0), ("pitch", 1.25), ("od", 9.4), ("height", 17.3), ("flange_d", 22.2), ("flange_h", 1.4)], &[]),
            row("M10", &[("d", 10.0), ("pitch", 1.5), ("od", 11.5), ("height", 12.7), ("flange_d", 25.4), ("flange_h", 1.6)], &[]),
        ],
    },
    // Its thread is squeezed so that the screw does not come loose: how much is in no source, so its solid is the plain one's and
    // only the picture shows it. Two heights a thread, told by their width across flats.
    WeldKind {
        id: "nut_hexagon_lock",
        name: "Locking Hexagon Weld Nut",
        label: "Weld nut, hexagon, locking",
        standard: "",
        source: "hardware catalogue",
        one_maker: true,
        group: Group::Nut,
        what: What::Nut,
        processes: &["23"],
        materials: &["Steel"],
        keys: &["d", "pitch", "af", "height", "pilot_d", "pilot_h"],
        proposed: &[],
        rows: &[
            row("M5", &[("d", 5.0), ("pitch", 0.8), ("af", 11.0), ("height", 6.4), ("pilot_d", 7.6), ("pilot_h", 0.9)], &[]),
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("af", 12.7), ("height", 6.1), ("pilot_d", 8.8), ("pilot_h", 1.0)], &[]),
            row("M6 af 13", &[("d", 6.0), ("pitch", 1.0), ("af", 13.0), ("height", 7.1), ("pilot_d", 9.1), ("pilot_h", 1.6)], &[]),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("af", 14.7), ("height", 7.6), ("pilot_d", 10.9), ("pilot_h", 1.0)], &[]),
            row("M8 af 15", &[("d", 8.0), ("pitch", 1.25), ("af", 15.0), ("height", 8.8), ("pilot_d", 11.1), ("pilot_h", 1.8)], &[]),
            row("M10", &[("d", 10.0), ("pitch", 1.5), ("af", 17.7), ("height", 8.86), ("pilot_d", 13.4), ("pilot_h", 1.16)], &[]),
            row("M10 af 18", &[("d", 10.0), ("pitch", 1.5), ("af", 18.0), ("height", 9.8), ("pilot_d", 13.6), ("pilot_h", 1.8)], &[]),
            row("M12", &[("d", 12.0), ("pitch", 1.75), ("af", 20.6), ("height", 10.66), ("pilot_d", 15.9), ("pilot_h", 1.26)], &[]),
            row("M12 af 21", &[("d", 12.0), ("pitch", 1.75), ("af", 21.0), ("height", 11.5), ("pilot_d", 16.1), ("pilot_h", 1.8)], &[]),
            row("M16", &[("d", 16.0), ("pitch", 2.0), ("af", 26.0), ("height", 14.3), ("pilot_d", 20.6), ("pilot_h", 1.3)], &[]),
        ],
    },
    // Thread in the middle, a tab on both sides. Its ends are rounded over nearly their whole width (photo): 0.45 of it is proposed.
    WeldKind {
        id: "nut_tab_double",
        name: "Tab Weld Nut, double",
        label: "Weld nut with two tabs",
        standard: "",
        source: "hardware catalogue",
        one_maker: true,
        group: Group::Nut,
        what: What::Nut,
        processes: &["21"],
        materials: STEELS,
        keys: &["d", "pitch", "plate_l", "width", "t", "corner_r", "pilot_d", "pilot_h"],
        proposed: &["corner_r"],
        rows: &[
            row(
                "M3.5",
                &[("d", 3.5), ("pitch", 0.6), ("plate_l", 22.0), ("width", 11.0), ("t", 2.4), ("corner_r", 4.95), ("pilot_d", 4.8), ("pilot_h", 0.8)],
                &[],
            ),
            row(
                "M4",
                &[("d", 4.0), ("pitch", 0.7), ("plate_l", 22.0), ("width", 11.0), ("t", 2.4), ("corner_r", 4.95), ("pilot_d", 5.2), ("pilot_h", 0.8)],
                &[],
            ),
            row(
                "M5",
                &[("d", 5.0), ("pitch", 0.8), ("plate_l", 22.0), ("width", 11.0), ("t", 2.4), ("corner_r", 4.95), ("pilot_d", 6.0), ("pilot_h", 0.8)],
                &[],
            ),
            row(
                "M6",
                &[("d", 6.0), ("pitch", 1.0), ("plate_l", 28.5), ("width", 13.0), ("t", 3.2), ("corner_r", 5.85), ("pilot_d", 7.6), ("pilot_h", 1.2)],
                &[],
            ),
            row(
                "M8",
                &[("d", 8.0), ("pitch", 1.25), ("plate_l", 38.0), ("width", 16.0), ("t", 3.6), ("corner_r", 7.2), ("pilot_d", 9.2), ("pilot_h", 2.0)],
                &[],
            ),
            row(
                "M10",
                &[
                    ("d", 10.0),
                    ("pitch", 1.5),
                    ("plate_l", 38.0),
                    ("width", 16.0),
                    ("t", 3.6),
                    ("corner_r", 7.2),
                    ("pilot_d", 11.8),
                    ("pilot_h", 2.4),
                ],
                &[],
            ),
            row(
                "M12",
                &[
                    ("d", 12.0),
                    ("pitch", 1.75),
                    ("plate_l", 38.0),
                    ("width", 19.4),
                    ("t", 4.8),
                    ("corner_r", 8.73),
                    ("pilot_d", 14.1),
                    ("pilot_h", 2.4),
                ],
                &[],
            ),
        ],
    },
    // Thread near one end, `hole_at` from it, as the inch nuts of the same length and width have it. Its ends are flat arcs that leave four
    // corners (photo): about the plate's middle, which is proposed. Its one projection melts.
    WeldKind {
        id: "nut_tab_single",
        name: "Tab Weld Nut",
        label: "Weld nut with one tab",
        standard: "",
        source: "hardware catalogue",
        one_maker: true,
        group: Group::Nut,
        what: What::Nut,
        processes: &["23"],
        materials: STEELS,
        keys: &["d", "pitch", "plate_l", "width", "t", "hole_at", "pilot_d", "pilot_h"],
        proposed: &["hole_at"],
        rows: &[
            row(
                "M3.5",
                &[("d", 3.5), ("pitch", 0.6), ("plate_l", 16.0), ("width", 11.0), ("t", 2.4), ("hole_at", 4.75), ("pilot_d", 4.8), ("pilot_h", 0.8)],
                &[],
            ),
            row(
                "M4",
                &[("d", 4.0), ("pitch", 0.7), ("plate_l", 16.0), ("width", 11.0), ("t", 2.4), ("hole_at", 4.75), ("pilot_d", 5.2), ("pilot_h", 0.8)],
                &[],
            ),
            row(
                "M5",
                &[("d", 5.0), ("pitch", 0.8), ("plate_l", 16.0), ("width", 11.0), ("t", 2.4), ("hole_at", 4.75), ("pilot_d", 6.0), ("pilot_h", 0.8)],
                &[],
            ),
            row(
                "M6",
                &[("d", 6.0), ("pitch", 1.0), ("plate_l", 20.5), ("width", 13.0), ("t", 3.2), ("hole_at", 6.35), ("pilot_d", 7.6), ("pilot_h", 1.2)],
                &[],
            ),
            row(
                "M8",
                &[("d", 8.0), ("pitch", 1.25), ("plate_l", 25.0), ("width", 16.0), ("t", 3.6), ("hole_at", 7.14), ("pilot_d", 9.2), ("pilot_h", 2.0)],
                &[],
            ),
            row(
                "M10",
                &[
                    ("d", 10.0),
                    ("pitch", 1.5),
                    ("plate_l", 28.5),
                    ("width", 16.0),
                    ("t", 3.6),
                    ("hole_at", 8.74),
                    ("pilot_d", 11.8),
                    ("pilot_h", 2.4),
                ],
                &[],
            ),
        ],
    },
    // The nut with two tabs, shorter: its two projections melt.
    WeldKind {
        id: "nut_rect",
        name: "Short Tab Weld Nut",
        label: "Weld nut, short plate with two projections",
        standard: "",
        source: "hardware catalogue",
        one_maker: true,
        group: Group::Nut,
        what: What::Nut,
        processes: &["23"],
        materials: STEELS,
        keys: &["d", "pitch", "plate_l", "width", "t", "corner_r", "pilot_d", "pilot_h"],
        proposed: &["corner_r"],
        rows: &[
            row(
                "M3.5",
                &[("d", 3.5), ("pitch", 0.6), ("plate_l", 16.0), ("width", 9.6), ("t", 2.4), ("corner_r", 4.32), ("pilot_d", 4.8), ("pilot_h", 0.8)],
                &[],
            ),
            row(
                "M4",
                &[("d", 4.0), ("pitch", 0.7), ("plate_l", 16.0), ("width", 9.6), ("t", 2.4), ("corner_r", 4.32), ("pilot_d", 5.2), ("pilot_h", 0.8)],
                &[],
            ),
            row(
                "M5",
                &[("d", 5.0), ("pitch", 0.8), ("plate_l", 16.0), ("width", 9.6), ("t", 2.4), ("corner_r", 4.32), ("pilot_d", 6.0), ("pilot_h", 0.8)],
                &[],
            ),
            row(
                "M6",
                &[("d", 6.0), ("pitch", 1.0), ("plate_l", 20.5), ("width", 13.0), ("t", 3.2), ("corner_r", 5.85), ("pilot_d", 7.6), ("pilot_h", 1.2)],
                &[],
            ),
            row(
                "M8",
                &[("d", 8.0), ("pitch", 1.25), ("plate_l", 25.0), ("width", 16.0), ("t", 3.6), ("corner_r", 7.2), ("pilot_d", 9.2), ("pilot_h", 2.0)],
                &[],
            ),
            row(
                "M12",
                &[
                    ("d", 12.0),
                    ("pitch", 1.75),
                    ("plate_l", 28.5),
                    ("width", 19.0),
                    ("t", 4.8),
                    ("corner_r", 8.55),
                    ("pilot_d", 14.0),
                    ("pilot_h", 2.4),
                ],
                &[],
            ),
        ],
    },
    // Welded with one leg, `foot_l` over the bend, its thread through the other, `height` over the bend, with the pilot on the inside of the
    // corner. How far the thread is from the corner is that of the inch nuts with the same legs; the bend is half the thickness inside.
    WeldKind {
        id: "nut_angle",
        name: "Corner Weld Nut",
        label: "Weld nut on an angle",
        standard: "",
        source: "hardware catalogue",
        one_maker: true,
        group: Group::Nut,
        what: What::Nut,
        processes: &["23"],
        materials: STEELS,
        keys: &["d", "pitch", "foot_w", "foot_l", "height", "t", "r", "hole_at", "pilot_d", "pilot_h"],
        proposed: &["r", "hole_at"],
        rows: &[
            row(
                "M5",
                &[("d", 5.0), ("pitch", 0.8), ("foot_w", 13.0), ("foot_l", 15.1), ("height", 16.6), ("t", 3.2), ("r", 1.6), ("hole_at", 6.7)],
                &[],
            ),
            row(
                "M6",
                &[
                    ("d", 6.0),
                    ("pitch", 1.0),
                    ("foot_w", 13.0),
                    ("foot_l", 19.1),
                    ("height", 19.1),
                    ("t", 3.2),
                    ("r", 1.6),
                    ("hole_at", 7.2),
                    ("pilot_d", 7.6),
                    ("pilot_h", 1.2),
                ],
                &[],
            ),
            row(
                "M8",
                &[
                    ("d", 8.0),
                    ("pitch", 1.25),
                    ("foot_w", 16.1),
                    ("foot_l", 25.4),
                    ("height", 25.4),
                    ("t", 3.6),
                    ("r", 1.8),
                    ("hole_at", 9.5),
                    ("pilot_d", 9.2),
                    ("pilot_h", 2.0),
                ],
                &[],
            ),
        ],
    },
    // The head is as wide as allowed and of its middle height; its three projections, under it, melt. The table gives no lengths:
    // those here are proposed.
    WeldKind {
        id: "screw_weld",
        name: "Weld Screw",
        label: "Weld screw",
        standard: "DIN 34817",
        source: "a dealer's table; not read from the standard",
        one_maker: false,
        group: Group::Screw,
        what: What::Screw,
        processes: &["23"],
        materials: STEELS,
        // `under` 0: welded on its head, the shank up. Left out or above 0: under its head, the shank through a hole.
        keys: &["d", "pitch", "head_d", "head_h", "under"],
        proposed: &["len"],
        rows: &[
            row("M5", &[("d", 5.0), ("pitch", 0.8), ("head_d", 10.0), ("head_h", 2.0)], L_SCREW),
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("head_d", 12.0), ("head_h", 2.5)], L_SCREW),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("head_d", 16.0), ("head_h", 3.0)], L_SCREW),
            row("M10", &[("d", 10.0), ("pitch", 1.5), ("head_d", 20.0), ("head_h", 4.0)], L_SCREW),
            row("M12", &[("d", 12.0), ("pitch", 1.5), ("head_d", 24.0), ("head_h", 4.8)], L_SCREW),
            row("M14", &[("d", 14.0), ("pitch", 1.5), ("head_d", 28.0), ("head_h", 5.6)], L_SCREW),
        ],
    },
    // No maker gives `r` or `tip` a figure: read off their drawings. The bump under the foot melts, and the end, thinned to about
    // 0.5 over the last 1 mm, is left as thick as the sheet.
    WeldKind {
        id: "earth_tab",
        name: "Earth Tab",
        label: "Earth tab, push-on",
        standard: "",
        source: "makers' catalogues",
        one_maker: false,
        group: Group::Earthing,
        what: What::Tab,
        processes: &["786"],
        materials: TAB_METALS,
        keys: TAB_KEYS,
        proposed: &["r", "tip"],
        rows: &[row(
            "6.3",
            &[
                ("t", 0.8),
                ("foot_w", 8.0),
                ("foot_l", 9.3),
                ("height", 11.3),
                ("tab_w", 6.3),
                ("tab_l", 8.0),
                ("hole", 1.65),
                ("hole_at", 4.0),
                ("r", 0.5),
                ("tip", 1.0),
                ("weld_at", 4.25),
            ],
            &[],
        )],
    },
    WeldKind {
        id: "earth_tab_double",
        name: "Earth Tab, double",
        label: "Earth tab, push-on, double",
        standard: "",
        source: "makers' catalogues",
        one_maker: false,
        group: Group::Earthing,
        what: What::Tab,
        processes: &["786"],
        materials: TAB_METALS,
        // (always welded in the middle of its foot)
        keys: &["t", "foot_w", "foot_l", "height", "tab_w", "tab_l", "hole", "hole_at", "r", "tip"],
        proposed: &["r", "tip"],
        rows: &[row(
            "6.3",
            &[
                ("t", 0.8),
                ("foot_w", 8.0),
                ("foot_l", 10.1),
                ("height", 11.3),
                ("tab_w", 6.3),
                ("tab_l", 8.0),
                ("hole", 1.65),
                ("hole_at", 4.0),
                ("r", 0.5),
                ("tip", 1.0),
            ],
            &[],
        )],
    },
    // What the maker does not dimension is scaled off its drawing: a flat foot of 8.4 and a blade of 10.5, which comes 8.4 high.
    WeldKind {
        id: "earth_tab_135",
        name: "Earth Tab, 135°",
        label: "Earth tab, push-on, 135°",
        standard: "",
        source: "stud catalogue",
        one_maker: true,
        group: Group::Earthing,
        what: What::Tab,
        processes: &["786"],
        materials: &[COPPER_PLATED],
        keys: TAB_KEYS,
        proposed: &["foot_l", "height", "tab_l", "hole", "hole_at", "r", "tip"],
        rows: &[row(
            "6.3",
            &[
                ("t", 0.8),
                ("foot_w", 8.0),
                ("foot_l", 8.4),
                ("height", 8.4),
                ("tab_w", 6.3),
                ("tab_l", 8.0),
                ("hole", 1.65),
                ("hole_at", 4.0),
                ("r", 0.5),
                ("tip", 1.0),
                ("weld_at", 4.25),
            ],
            &[],
        )],
    },
    // The maker's letters do not fit its drawing: read as a foot of 10.9 and blades of 12, both to where the outsides would meet without a
    // bend. That is 9.8 of flat foot and 9.05 high. The sheet, 0.8, is scaled off the drawing.
    WeldKind {
        id: "earth_tab_double_135",
        name: "Earth Tab, double, 135°",
        label: "Earth tab, push-on, double, 135°",
        standard: "",
        source: "stud catalogue",
        one_maker: true,
        group: Group::Earthing,
        what: What::Tab,
        processes: &["786"],
        materials: &[COPPER_PLATED, "Stainless Steel", "Aluminum"],
        keys: &["t", "foot_w", "foot_l", "height", "tab_w", "tab_l", "hole", "hole_at", "r", "tip"],
        proposed: &["t", "foot_l", "height", "hole_at", "r", "tip"],
        rows: &[row(
            "6.3",
            &[
                ("t", 0.8),
                ("foot_w", 8.0),
                ("foot_l", 9.8),
                ("height", 9.05),
                ("tab_w", 6.3),
                ("tab_l", 8.1),
                ("hole", 1.7),
                ("hole_at", 4.0),
                ("r", 0.5),
                ("tip", 1.0),
            ],
            &[],
        )],
    },
    // The foot of M6 is two sellers', that of M8 between their 9 and 9.9. How high it is, 1, and its disc, 2: in no source.
    WeldKind {
        id: "earth_collar",
        name: "Earth Collar Stud",
        label: "Earth collar stud",
        standard: "",
        source: "stud catalogue, 2021",
        one_maker: true,
        group: Group::Earthing,
        what: What::Stud,
        processes: &["784"],
        materials: STEELS_OR_PLATED,
        keys: &["d", "pitch", "foot", "foot_h", "flange_d", "flange_h"],
        proposed: &["foot", "foot_h", "flange_h"],
        rows: &[
            row("M6x17.5", &[("d", 6.0), ("pitch", 1.0), ("foot", 8.0), ("foot_h", 1.0), ("flange_d", 14.0), ("flange_h", 2.0)], &[17.5]),
            row("M6x18", &[("d", 6.0), ("pitch", 1.0), ("foot", 8.0), ("foot_h", 1.0), ("flange_d", 12.0), ("flange_h", 2.0)], &[18.0]),
            row("M6x19.8", &[("d", 6.0), ("pitch", 1.0), ("foot", 8.0), ("foot_h", 1.0), ("flange_d", 12.0), ("flange_h", 2.0)], &[19.8]),
            row("M6x24", &[("d", 6.0), ("pitch", 1.0), ("foot", 8.0), ("foot_h", 1.0), ("flange_d", 12.0), ("flange_h", 2.0)], &[24.0]),
            row("M8x20.5", &[("d", 8.0), ("pitch", 1.25), ("foot", 9.0), ("foot_h", 1.0), ("flange_d", 14.0), ("flange_h", 2.0)], &[20.5]),
            row("M8x21", &[("d", 8.0), ("pitch", 1.25), ("foot", 9.0), ("foot_h", 1.0), ("flange_d", 15.0), ("flange_h", 2.0)], &[21.0]),
            row("M8x25", &[("d", 8.0), ("pitch", 1.25), ("foot", 9.0), ("foot_h", 1.0), ("flange_d", 14.0), ("flange_h", 2.0)], &[25.0]),
        ],
    },
    // Foot 1.2 d, 1 high, and a disc 2 high: in no source.
    WeldKind {
        id: "earth_flange",
        name: "Large Flange Stud",
        label: "Large flange stud",
        standard: "",
        source: "stud catalogue, 2021",
        one_maker: true,
        group: Group::Earthing,
        what: What::Stud,
        processes: &["784"],
        materials: &["Steel", COPPER_PLATED, "Stainless Steel", "Aluminum"],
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
    // Welded with the whole underside of its base, on which the cable's lug lies. How high the base is only one of them says.
    WeldKind {
        id: "earth_base",
        name: "Earth Stud, thick base",
        label: "Earth stud with a thick base",
        standard: "",
        source: "two makers' data sheets",
        one_maker: false,
        group: Group::Earthing,
        what: What::Stud,
        processes: &["786"],
        materials: &[COPPER_PLATED, "Stainless Steel"],
        keys: &["d", "pitch", "flange_d", "flange_h"],
        proposed: &["flange_h"],
        rows: &[
            row("M6x16", &[("d", 6.0), ("pitch", 1.0), ("flange_d", 12.7), ("flange_h", 3.0)], &[16.0]),
            row("M8x16", &[("d", 8.0), ("pitch", 1.25), ("flange_d", 12.7), ("flange_h", 3.0)], &[16.0]),
        ],
    },
    // The head's height is the whole height less the shank's: 4 - 3, 4.15 - 3, 5.4 - 4.35, 10 - 8.2.
    WeldKind {
        id: "pin_t",
        name: "T-Pin",
        label: "T-pin",
        standard: "",
        source: "makers' catalogues",
        one_maker: false,
        group: Group::Pin,
        what: What::Pin,
        processes: &["784"],
        materials: &["Stainless Steel", "Steel", COPPER_PLATED],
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
        materials: STEELS,
        keys: &["d"],
        proposed: &[],
        rows: &[row("3", &[("d", 3.0)], L_25_300), row("4", &[("d", 4.0)], L_25_500), row("5", &[("d", 5.0)], L_25_500)],
    },
    WeldKind {
        id: "pin_cup",
        name: "Cup Head Pin",
        label: "Insulation pin with cup head",
        standard: "",
        source: "makers' catalogues",
        one_maker: false,
        group: Group::Pin,
        what: What::Pin,
        processes: &["786"],
        materials: &[COPPER_PLATED, "Steel", "Stainless Steel"],
        keys: &["d", "head_d", "head_h"],
        proposed: &["head_h"],
        rows: &[row("2.7", &[("d", 2.7), ("head_d", 30.0), ("head_h", 0.4)], L_CUP)],
    },
    // A sleeve on its shank and paper under its head, in no source with sizes: only the picture shows them.
    WeldKind {
        id: "pin_cup_insulated",
        name: "Cup Head Pin, insulated",
        label: "Insulation pin with insulated cup head",
        standard: "",
        source: "makers' catalogues",
        one_maker: false,
        group: Group::Pin,
        what: What::Pin,
        processes: &["786"],
        materials: &[COPPER_PLATED, "Steel"],
        keys: &["d", "head_d", "head_h"],
        proposed: &["head_h"],
        rows: &[
            row("2 head 30", &[("d", 2.0), ("head_d", 30.0), ("head_h", 0.4)], L_CUP_2),
            row("2.7 head 30", &[("d", 2.7), ("head_d", 30.0), ("head_h", 0.4)], L_CUP_30),
            row("2.7 head 38", &[("d", 2.7), ("head_d", 38.0), ("head_h", 0.4)], L_CUP_38),
        ],
    },
    // Its small head and its point have no figures anywhere: drawn as a plain pin.
    WeldKind {
        id: "pin_nail",
        name: "Insulation Nail",
        label: "Insulation nail",
        standard: "",
        source: "makers' catalogues",
        one_maker: false,
        group: Group::Pin,
        what: What::Pin,
        processes: &["786"],
        materials: &[COPPER_PLATED, "Stainless Steel", "Aluminum"],
        keys: &["d"],
        proposed: &[],
        rows: &[
            row("2", &[("d", 2.0)], L_NAIL_2),
            row("2.5", &[("d", 2.5)], L_NAIL_25),
            row("2.6", &[("d", 2.6)], L_NAIL_26),
            row("3", &[("d", 3.0)], L_NAIL_3),
        ],
    },
    // Named by its thread, its width and its height. The small chamfer at the free end of the first fourteen is left off.
    WeldKind {
        id: "boss_thread",
        name: "Threaded Boss",
        label: "Threaded boss",
        standard: "",
        source: "GOST 21130-75, Annex 2; maker's data sheet",
        one_maker: false,
        group: Group::Boss,
        what: What::Stud,
        processes: &["135"],
        materials: STEELS,
        keys: &["d", "pitch", "od", "height"],
        proposed: &[],
        rows: &[
            row("M4 9x6", &[("d", 4.0), ("pitch", 0.7), ("od", 9.0), ("height", 6.0)], &[]),
            row("M4 9x12", &[("d", 4.0), ("pitch", 0.7), ("od", 9.0), ("height", 12.0)], &[]),
            row("M5 11x8", &[("d", 5.0), ("pitch", 0.8), ("od", 11.0), ("height", 8.0)], &[]),
            row("M5 11x16", &[("d", 5.0), ("pitch", 0.8), ("od", 11.0), ("height", 16.0)], &[]),
            row("M6 12x10", &[("d", 6.0), ("pitch", 1.0), ("od", 12.0), ("height", 10.0)], &[]),
            row("M6 12x20", &[("d", 6.0), ("pitch", 1.0), ("od", 12.0), ("height", 20.0)], &[]),
            row("M8 17x12", &[("d", 8.0), ("pitch", 1.25), ("od", 17.0), ("height", 12.0)], &[]),
            row("M8 17x25", &[("d", 8.0), ("pitch", 1.25), ("od", 17.0), ("height", 25.0)], &[]),
            row("M10 21x14", &[("d", 10.0), ("pitch", 1.5), ("od", 21.0), ("height", 14.0)], &[]),
            row("M10 21x28", &[("d", 10.0), ("pitch", 1.5), ("od", 21.0), ("height", 28.0)], &[]),
            row("M12 24x15", &[("d", 12.0), ("pitch", 1.75), ("od", 24.0), ("height", 15.0)], &[]),
            row("M12 24x30", &[("d", 12.0), ("pitch", 1.75), ("od", 24.0), ("height", 30.0)], &[]),
            row("M16 35x20", &[("d", 16.0), ("pitch", 2.0), ("od", 35.0), ("height", 20.0)], &[]),
            row("M16 35x40", &[("d", 16.0), ("pitch", 2.0), ("od", 35.0), ("height", 40.0)], &[]),
            // (from here on one maker's)
            row("M4 10x10", &[("d", 4.0), ("pitch", 0.7), ("od", 10.0), ("height", 10.0)], &[]),
            row("M4 10x15", &[("d", 4.0), ("pitch", 0.7), ("od", 10.0), ("height", 15.0)], &[]),
            row("M4 15x10", &[("d", 4.0), ("pitch", 0.7), ("od", 15.0), ("height", 10.0)], &[]),
            row("M5 10x10", &[("d", 5.0), ("pitch", 0.8), ("od", 10.0), ("height", 10.0)], &[]),
            row("M5 12x10", &[("d", 5.0), ("pitch", 0.8), ("od", 12.0), ("height", 10.0)], &[]),
            row("M5 15x10", &[("d", 5.0), ("pitch", 0.8), ("od", 15.0), ("height", 10.0)], &[]),
            row("M5 15x15", &[("d", 5.0), ("pitch", 0.8), ("od", 15.0), ("height", 15.0)], &[]),
            row("M6 15x10", &[("d", 6.0), ("pitch", 1.0), ("od", 15.0), ("height", 10.0)], &[]),
            row("M6 15x15", &[("d", 6.0), ("pitch", 1.0), ("od", 15.0), ("height", 15.0)], &[]),
            row("M6 15x20", &[("d", 6.0), ("pitch", 1.0), ("od", 15.0), ("height", 20.0)], &[]),
            row("M6 16x23", &[("d", 6.0), ("pitch", 1.0), ("od", 16.0), ("height", 23.0)], &[]),
            row("M6 20x10", &[("d", 6.0), ("pitch", 1.0), ("od", 20.0), ("height", 10.0)], &[]),
            row("M8 15x15", &[("d", 8.0), ("pitch", 1.25), ("od", 15.0), ("height", 15.0)], &[]),
            row("M8 15x20", &[("d", 8.0), ("pitch", 1.25), ("od", 15.0), ("height", 20.0)], &[]),
            row("M8 18x13", &[("d", 8.0), ("pitch", 1.25), ("od", 18.0), ("height", 13.0)], &[]),
            row("M8 19x15", &[("d", 8.0), ("pitch", 1.25), ("od", 19.0), ("height", 15.0)], &[]),
            row("M8 19x18", &[("d", 8.0), ("pitch", 1.25), ("od", 19.0), ("height", 18.0)], &[]),
            row("M8 19x20", &[("d", 8.0), ("pitch", 1.25), ("od", 19.0), ("height", 20.0)], &[]),
            row("M8 20x15", &[("d", 8.0), ("pitch", 1.25), ("od", 20.0), ("height", 15.0)], &[]),
            row("M8 20x20", &[("d", 8.0), ("pitch", 1.25), ("od", 20.0), ("height", 20.0)], &[]),
            row("M8 20x25", &[("d", 8.0), ("pitch", 1.25), ("od", 20.0), ("height", 25.0)], &[]),
            row("M8 20x30", &[("d", 8.0), ("pitch", 1.25), ("od", 20.0), ("height", 30.0)], &[]),
            row("M10 20x15", &[("d", 10.0), ("pitch", 1.5), ("od", 20.0), ("height", 15.0)], &[]),
            row("M10 20x20", &[("d", 10.0), ("pitch", 1.5), ("od", 20.0), ("height", 20.0)], &[]),
            row("M10 20x30", &[("d", 10.0), ("pitch", 1.5), ("od", 20.0), ("height", 30.0)], &[]),
            row("M12 22x20", &[("d", 12.0), ("pitch", 1.75), ("od", 22.0), ("height", 20.0)], &[]),
        ],
    },
    // The thread depth of 30 is a maker's; the others, 1.5 d, are proposed. The rounded edge at the top is left off.
    WeldKind {
        id: "boss_blind",
        name: "Earthing Boss",
        label: "Earthing boss, blind thread",
        standard: "",
        source: "makers' data sheets",
        one_maker: false,
        group: Group::Boss,
        what: What::Stud,
        processes: &["135"],
        materials: &["Stainless Steel", "Steel"],
        keys: &["d", "pitch", "od", "height", "bore_l"],
        proposed: &["bore_l"],
        rows: &[
            row("M8 25x25", &[("d", 8.0), ("pitch", 1.25), ("od", 25.0), ("height", 25.0), ("bore_l", 12.0)], &[]),
            row("M8 30x30", &[("d", 8.0), ("pitch", 1.25), ("od", 30.0), ("height", 30.0), ("bore_l", 12.0)], &[]),
            row("M10 30x30", &[("d", 10.0), ("pitch", 1.5), ("od", 30.0), ("height", 30.0), ("bore_l", 30.0)], &[]),
            row("M10 40x40", &[("d", 10.0), ("pitch", 1.5), ("od", 40.0), ("height", 40.0), ("bore_l", 15.0)], &[]),
            row("M10 45x50", &[("d", 10.0), ("pitch", 1.5), ("od", 45.0), ("height", 50.0), ("bore_l", 30.0)], &[]),
            row("M10 50x50", &[("d", 10.0), ("pitch", 1.5), ("od", 50.0), ("height", 50.0), ("bore_l", 15.0)], &[]),
            row("M12 40x40", &[("d", 12.0), ("pitch", 1.75), ("od", 40.0), ("height", 40.0), ("bore_l", 18.0)], &[]),
            row("M12 50x50", &[("d", 12.0), ("pitch", 1.75), ("od", 50.0), ("height", 50.0), ("bore_l", 30.0)], &[]),
            row("M16 50x50", &[("d", 16.0), ("pitch", 2.0), ("od", 50.0), ("height", 50.0), ("bore_l", 30.0)], &[]),
        ],
    },
    // How deep the thread goes is in no source: drawn right through the boss and the plate.
    WeldKind {
        id: "plate_clamp",
        name: "Pipe Clamp Plate",
        label: "Weld plate for a pipe clamp",
        standard: "DIN 3015",
        source: "maker's data sheet; not read from the standard",
        one_maker: true,
        group: Group::Plate,
        what: What::Stud,
        processes: &["135"],
        materials: STEELS,
        keys: &["d", "pitch", "plate_l", "width", "t", "apart", "boss_d", "boss_h"],
        proposed: &[],
        rows: &[
            row(
                "M6 light 1",
                &[("d", 6.0), ("pitch", 1.0), ("plate_l", 36.0), ("width", 30.0), ("t", 3.0), ("apart", 20.0), ("boss_d", 12.0), ("boss_h", 6.5)],
                &[],
            ),
            row(
                "M6 light 2",
                &[("d", 6.0), ("pitch", 1.0), ("plate_l", 42.0), ("width", 30.0), ("t", 3.0), ("apart", 26.0), ("boss_d", 12.0), ("boss_h", 6.5)],
                &[],
            ),
            row(
                "M6 light 3",
                &[("d", 6.0), ("pitch", 1.0), ("plate_l", 50.0), ("width", 30.0), ("t", 3.0), ("apart", 33.0), ("boss_d", 12.0), ("boss_h", 6.5)],
                &[],
            ),
            row(
                "M6 light 4",
                &[("d", 6.0), ("pitch", 1.0), ("plate_l", 60.0), ("width", 30.0), ("t", 3.0), ("apart", 40.0), ("boss_d", 12.0), ("boss_h", 6.5)],
                &[],
            ),
            row(
                "M6 light 5",
                &[("d", 6.0), ("pitch", 1.0), ("plate_l", 71.0), ("width", 30.0), ("t", 3.0), ("apart", 52.0), ("boss_d", 12.0), ("boss_h", 6.5)],
                &[],
            ),
            row(
                "M6 light 6",
                &[("d", 6.0), ("pitch", 1.0), ("plate_l", 88.0), ("width", 30.0), ("t", 3.0), ("apart", 66.0), ("boss_d", 12.0), ("boss_h", 6.5)],
                &[],
            ),
            row(
                "M6 light 7",
                &[("d", 6.0), ("pitch", 1.0), ("plate_l", 122.0), ("width", 30.0), ("t", 5.0), ("apart", 94.0), ("boss_d", 12.0), ("boss_h", 6.5)],
                &[],
            ),
            row(
                "M6 light 8",
                &[("d", 6.0), ("pitch", 1.0), ("plate_l", 148.0), ("width", 30.0), ("t", 5.0), ("apart", 120.0), ("boss_d", 12.0), ("boss_h", 6.5)],
                &[],
            ),
            row(
                "M10 heavy 1",
                &[("d", 10.0), ("pitch", 1.5), ("plate_l", 74.0), ("width", 30.0), ("t", 8.0), ("apart", 33.0), ("boss_d", 18.0), ("boss_h", 8.0)],
                &[],
            ),
            row(
                "M10 heavy 2",
                &[("d", 10.0), ("pitch", 1.5), ("plate_l", 86.0), ("width", 30.0), ("t", 8.0), ("apart", 45.0), ("boss_d", 18.0), ("boss_h", 8.0)],
                &[],
            ),
            row(
                "M10 heavy 3",
                &[("d", 10.0), ("pitch", 1.5), ("plate_l", 100.0), ("width", 30.0), ("t", 8.0), ("apart", 60.0), ("boss_d", 18.0), ("boss_h", 8.0)],
                &[],
            ),
            row(
                "M12 heavy 4",
                &[("d", 12.0), ("pitch", 1.75), ("plate_l", 140.0), ("width", 45.0), ("t", 10.0), ("apart", 90.0), ("boss_d", 20.0), ("boss_h", 8.0)],
                &[],
            ),
            row(
                "M16 heavy 5",
                &[
                    ("d", 16.0),
                    ("pitch", 2.0),
                    ("plate_l", 180.0),
                    ("width", 60.0),
                    ("t", 10.0),
                    ("apart", 122.0),
                    ("boss_d", 24.0),
                    ("boss_h", 12.0),
                ],
                &[],
            ),
            row(
                "M20 heavy 6",
                &[
                    ("d", 20.0),
                    ("pitch", 2.5),
                    ("plate_l", 226.0),
                    ("width", 80.0),
                    ("t", 15.0),
                    ("apart", 168.0),
                    ("boss_d", 30.0),
                    ("boss_h", 18.0),
                ],
                &[],
            ),
            row(
                "M24 heavy 7",
                &[
                    ("d", 24.0),
                    ("pitch", 3.0),
                    ("plate_l", 270.0),
                    ("width", 90.0),
                    ("t", 15.0),
                    ("apart", 205.0),
                    ("boss_d", 35.0),
                    ("boss_h", 21.0),
                ],
                &[],
            ),
            row(
                "M30 heavy 8",
                &[
                    ("d", 30.0),
                    ("pitch", 3.5),
                    ("plate_l", 340.0),
                    ("width", 120.0),
                    ("t", 25.0),
                    ("apart", 265.0),
                    ("boss_d", 45.0),
                    ("boss_h", 21.0),
                ],
                &[],
            ),
            row(
                "M30 heavy 9",
                &[
                    ("d", 30.0),
                    ("pitch", 3.5),
                    ("plate_l", 520.0),
                    ("width", 160.0),
                    ("t", 30.0),
                    ("apart", 395.0),
                    ("boss_d", 50.0),
                    ("boss_h", 38.0),
                ],
                &[],
            ),
            row(
                "M30 heavy 10",
                &[
                    ("d", 30.0),
                    ("pitch", 3.5),
                    ("plate_l", 680.0),
                    ("width", 180.0),
                    ("t", 30.0),
                    ("apart", 534.0),
                    ("boss_d", 50.0),
                    ("boss_h", 38.0),
                ],
                &[],
            ),
        ],
    },
    // Square: its weights say so. That its four threads go right through and its corners' radius are proposed.
    WeldKind {
        id: "plate_threaded",
        name: "Threaded Weld Plate",
        label: "Weld plate with four threads",
        standard: "",
        source: "maker's catalogue",
        one_maker: true,
        group: Group::Plate,
        what: What::Stud,
        processes: &["135"],
        materials: &["Stainless Steel"],
        keys: &["d", "pitch", "width", "t", "holes_apart", "corner_r"],
        proposed: &["corner_r"],
        rows: &[
            row("150 M10", &[("d", 10.0), ("pitch", 1.5), ("width", 150.0), ("t", 20.0), ("holes_apart", 100.0), ("corner_r", 10.0)], &[]),
            row("200 M10", &[("d", 10.0), ("pitch", 1.5), ("width", 200.0), ("t", 20.0), ("holes_apart", 125.0), ("corner_r", 10.0)], &[]),
            row("200 M10 wide", &[("d", 10.0), ("pitch", 1.5), ("width", 200.0), ("t", 20.0), ("holes_apart", 150.0), ("corner_r", 10.0)], &[]),
            row("250 M10", &[("d", 10.0), ("pitch", 1.5), ("width", 250.0), ("t", 20.0), ("holes_apart", 200.0), ("corner_r", 10.0)], &[]),
            row("300 M12", &[("d", 12.0), ("pitch", 1.75), ("width", 300.0), ("t", 20.0), ("holes_apart", 250.0), ("corner_r", 10.0)], &[]),
        ],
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

    /// Thirty kinds; each size once, with all its kind's keys (but a screw's `under`, which says how it stands, and the pilot a corner nut M5
    /// does not have), every figure above zero, its lengths rising.
    #[test]
    fn weld_on_small_tables_are_whole_w904() {
        assert_eq!(KINDS.len(), 30);
        for k in KINDS {
            assert!(k.proposed.iter().all(|p| k.keys.contains(p) || *p == "len"), "{}", k.id);
            for (j, r) in k.rows.iter().enumerate() {
                let bare = k.id == "nut_angle" && r.size == "M5";
                let left_out = |key: &str| (k.what == What::Screw && key == "under") || (bare && key.starts_with("pilot"));
                let keys: Vec<&str> = k.keys.iter().copied().filter(|key| !left_out(key)).collect();
                assert!(k.rows[..j].iter().all(|other| other.size != r.size), "{} {} twice", k.id, r.size);
                assert_eq!(r.dims.iter().map(|(key, _)| *key).collect::<Vec<_>>(), keys, "{} {}", k.id, r.size);
                assert!(r.dims.iter().all(|(_, v)| *v > 0.0), "{} {}", k.id, r.size);
                assert!(r.lengths.windows(2).all(|w| w[0] < w[1]), "{} {}", k.id, r.size);
            }
        }
    }

    /// M8 flanged: flange 22.5, M8x1 the same but for its thread; the 5 mm T-pin stands 8.2 + 1.8 = 10 high; an M8 earth stud's foot is 1.2 x 8 = 9.6.
    #[test]
    fn weld_on_small_sizes_are_their_sources_w904() {
        assert_eq!(dim("nut_flanged", "M8", "flange_d"), 22.5);
        assert_eq!((dim("nut_flanged", "M8x1", "flange_d"), dim("nut_flanged", "M8x1", "pitch")), (22.5, 1.0));
        assert_eq!((dim("nut_closed", "M8", "height"), dim("boss_blind", "M12 50x50", "bore_l")), (25.0, 30.0));
        assert_eq!((dim("plate_clamp", "M10 heavy 1", "apart"), dim("plate_clamp", "M10 heavy 1", "plate_l")), (33.0, 74.0));
        assert!((dim("pin_t", "5x10", "under") + dim("pin_t", "5x10", "head_h") - 10.0).abs() < 1e-9);
        assert_eq!(dim("earth_flange", "M8x22 disc 14", "foot"), 9.6);
        assert_eq!(dim("nut_hexagon", "M14", "pilot_h"), 1.8);
        // the thread of a corner nut M8 is 15.9 from its corner, 25.4 - 15.9 = 9.5 from its end
        assert!((dim("nut_angle", "M8", "hole_at") - 9.5).abs() < 1e-9);
        assert_eq!((dim("nut_tab_double", "M12", "width"), dim("nut_rect", "M12", "plate_l")), (19.4, 28.5));
        assert_eq!((dim("plate_threaded", "200 M10 wide", "holes_apart"), dim("nut_barrel_round", "M10", "height")), (150.0, 12.7));
    }

    /// DIN 34817: M5 to M14 with heads twice as wide as their threads, M8 3 high; seven lengths each, which no source gives.
    #[test]
    fn weld_on_the_weld_screw_has_its_rows() {
        let k = KINDS.iter().find(|k| k.id == "screw_weld").unwrap();
        assert_eq!(k.rows.iter().map(|r| r.size).collect::<Vec<_>>(), ["M5", "M6", "M8", "M10", "M12", "M14"]);
        assert!(k.rows.iter().all(|r| r.lengths.len() == 7 && dim(k.id, r.size, "head_d") == 2.0 * dim(k.id, r.size, "d")));
        assert_eq!((dim(k.id, "M8", "head_h"), dim(k.id, "M12", "pitch"), k.proposed), (3.0, 1.5, &["len"][..]));
    }
}
