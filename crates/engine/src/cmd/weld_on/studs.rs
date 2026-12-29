//! The studs of the Weld-on Parts tool and their sizes, in millimetres: ISO 13918:2017, and makers' kinds.
//!
//! How a stud's keys read: `d` is the shank or outer thread, with a `pitch` when it is threaded; `foot` is the
//! diameter on the plate, else `flange_d`, else `d`; `plain` is the length from the plate without a thread; an
//! internal thread is `bore` (its nominal size), `pitch` and `bore_l` deep, and `d` is then a plain shank.
//! One with a `thread_l` is threaded for that length from its free end. A flat stud is a bar `width` by `t` on its end; its `hole` is
//! `hole_at` below its top, its `slit` `slit_l` deep.
//! A range of lengths in the standard is listed in the steps of its Table 5; other lengths are typed.
use super::{COPPER_PLATED, Group, Row, SHORT_CYCLE, STEELS, TIP_IGNITION, WeldKind, What};

const L_15_100: &[f64] = &[15.0, 20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0, 65.0, 70.0, 80.0, 100.0];
const L_25_100: &[f64] = &[25.0, 30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0, 65.0, 70.0, 80.0, 100.0];
const L_30_100: &[f64] = &[30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0, 65.0, 70.0, 80.0, 100.0];
const L_40_100: &[f64] = &[40.0, 45.0, 50.0, 55.0, 60.0, 65.0, 70.0, 80.0, 100.0];
const L_20_100: &[f64] = &[20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0, 65.0, 70.0, 80.0, 100.0];
const L_15_60: &[f64] = &[15.0, 20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0];
const L_20_150: &[f64] = &[20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0, 65.0, 70.0, 80.0, 100.0, 140.0, 150.0];
const L_20_160: &[f64] = &[20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0, 65.0, 70.0, 80.0, 100.0, 140.0, 150.0, 160.0];
const L_35_160: &[f64] = &[35.0, 40.0, 45.0, 50.0, 55.0, 60.0, 65.0, 70.0, 80.0, 100.0, 140.0, 150.0, 160.0];
const L_50_160: &[f64] = &[50.0, 70.0, 80.0, 100.0, 140.0, 150.0, 160.0];
const L_6_20: &[f64] = &[6.0, 8.0, 10.0, 12.0, 16.0, 20.0];
const L_8_25: &[f64] = &[8.0, 10.0, 12.0, 16.0, 20.0, 25.0];
const L_10_30: &[f64] = &[10.0, 12.0, 16.0, 20.0, 25.0, 30.0];
const L_12_40: &[f64] = &[12.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0];
const L_16_40: &[f64] = &[16.0, 20.0, 25.0, 30.0, 35.0, 40.0];
const L_8_40: &[f64] = &[8.0, 10.0, 12.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0];
const L_15_40: &[f64] = &[15.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0];
const L_10_40: &[f64] = &[10.0, 12.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0];
// Tip ignition, from the least length of ISO 13918 on: what two or more makers list for the size, in any metal.
// The sizes past the standard's M3 to M8 are makers': M2.5 two of them, M10 four (its flange 10.5 to 11.5, 10.7 at most), M12 two.
const L_PT_M25: &[f64] = &[8.0, 12.0, 15.0, 20.0, 25.0];
const L_PT_M10: &[f64] = &[12.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0];
const L_PT_M12: &[f64] = &[15.0, 20.0, 25.0, 30.0, 35.0, 40.0];
const L_PS_M12: &[f64] = &[15.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0];
const L_UT_8: &[f64] = &[12.0, 15.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0];
const L_IT_3: &[f64] = &[8.0, 10.0, 12.0, 15.0, 16.0, 20.0, 25.0, 30.0];
const L_IT_8: &[f64] = &[15.0, 20.0, 25.0, 30.0, 35.0, 40.0];
const L_PT_M3: &[f64] = &[6.0, 8.0, 10.0, 12.0, 15.0, 16.0, 20.0, 25.0, 30.0, 40.0];
const L_PT_M4: &[f64] = &[8.0, 10.0, 12.0, 15.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0, 50.0];
const L_PT_M5: &[f64] = &[10.0, 12.0, 15.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0];
const L_PT_M6: &[f64] = &[10.0, 12.0, 15.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0];
const L_PT_M8: &[f64] = &[12.0, 15.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0];
const L_UT_3: &[f64] = &[8.0, 10.0, 12.0, 15.0, 16.0, 20.0, 25.0];
const L_UT_4: &[f64] = &[8.0, 10.0, 12.0, 15.0, 16.0, 20.0, 25.0, 30.0, 35.0];
const L_UT_5: &[f64] = &[12.0, 15.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0, 50.0];
const L_UT_6: &[f64] = &[12.0, 15.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0];
// Shear connectors, after welding: what two makers list, and the European approvals ETA-03/0041 and ETA-03/0039.
const L_SD_10: &[f64] = &[50.0, 75.0, 100.0, 125.0, 150.0, 175.0, 200.0];
const L_SD_13: &[f64] = &[50.0, 75.0, 100.0, 125.0, 150.0, 175.0, 200.0, 225.0, 250.0];
const L_SD_16: &[f64] = &[50.0, 75.0, 100.0, 125.0, 150.0, 175.0, 200.0, 225.0, 250.0, 275.0, 300.0];
const L_SD_19: &[f64] =
    &[60.0, 75.0, 80.0, 90.0, 100.0, 105.0, 110.0, 120.0, 125.0, 130.0, 150.0, 175.0, 200.0, 225.0, 250.0, 275.0, 300.0, 325.0, 350.0];
const L_SD_22: &[f64] = &[75.0, 90.0, 100.0, 120.0, 125.0, 150.0, 175.0, 200.0, 225.0, 250.0, 275.0, 300.0, 325.0, 350.0];
const L_SD_25: &[f64] = &[75.0, 100.0, 125.0, 150.0, 175.0, 180.0, 200.0, 225.0, 250.0, 275.0, 300.0, 325.0, 350.0];
const L_FIR_TIP: &[f64] = &[9.0, 14.2, 16.5, 18.0, 25.0];
const L_PAINT: &[f64] = &[10.0, 12.0, 15.0, 16.0, 20.0, 25.0, 30.0];
// Plain pins of 8: 12, 22 and 46 are a maker's.
const L_US_8: &[f64] = &[12.0, 15.0, 16.0, 20.0, 22.0, 25.0, 30.0, 35.0, 40.0, 46.0];
const L_UT_7: &[f64] = &[15.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0];
const L_IT: &[f64] = &[10.0, 12.0, 15.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0];
// Partially threaded: Table 5, and what a maker adds.
const L_PD_M12: &[f64] = &[
    25.0, 30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0, 65.0, 70.0, 80.0, 90.0, 100.0, 110.0, 120.0, 130.0, 140.0, 150.0, 160.0, 170.0, 180.0, 190.0,
    200.0, 300.0,
];
const L_PD_M16: &[f64] = &[30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0, 65.0, 70.0, 80.0, 90.0, 100.0, 110.0, 120.0, 130.0, 140.0, 150.0, 160.0, 300.0];
const L_10: &[f64] = &[10.0];
const L_15: &[f64] = &[15.5];
const L_16_8: &[f64] = &[16.8];
const L_19: &[f64] = &[19.0];
const L_10_35: &[f64] = &[10.0, 12.0, 16.0, 20.0, 25.0, 30.0, 35.0];
const L_9_30: &[f64] = &[9.0, 12.0, 14.2, 16.5, 18.0, 18.2, 20.0, 25.0, 30.0];
const L_18_21: &[f64] = &[18.0, 21.0];
const L_18_18: &[f64] = &[18.0];
const L_16_25: &[f64] = &[15.5, 16.0, 21.0, 25.0];

const fn row(size: &'static str, dims: &'static [(&'static str, f64)], lengths: &'static [f64]) -> Row {
    Row { size, dims, lengths }
}

/// The stud kinds, in the order the panel lists them.
pub(crate) static KINDS: &[WeldKind] = &[
    // Table 3, PDF page 16.
    WeldKind {
        id: "stud_fd",
        name: "Weld Stud FD",
        label: "Weld stud, fully threaded",
        standard: "ISO 13918 FD",
        source: "ISO 13918:2017 Table 3",
        one_maker: false,
        group: Group::Stud,
        what: What::Stud,
        processes: &["783"],
        materials: STEELS,
        keys: &["d", "pitch", "collar_d", "collar_h"],
        proposed: &[],
        rows: &[
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("collar_d", 8.5), ("collar_h", 4.0)], L_15_100),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("collar_d", 11.0), ("collar_h", 4.0)], L_15_100),
            row("M10", &[("d", 10.0), ("pitch", 1.5), ("collar_d", 13.0), ("collar_h", 4.0)], L_15_100),
            row("M12", &[("d", 12.0), ("pitch", 1.75), ("collar_d", 16.0), ("collar_h", 5.0)], L_25_100),
            row("M16", &[("d", 16.0), ("pitch", 2.0), ("collar_d", 21.0), ("collar_h", 7.0)], L_30_100),
            row("M20", &[("d", 20.0), ("pitch", 2.5), ("collar_d", 26.0), ("collar_h", 7.0)], L_40_100),
        ],
    },
    // Table 4, PDF page 17.
    WeldKind {
        id: "stud_md",
        name: "Weld Stud MD",
        label: "Weld stud, virtually fully threaded",
        standard: "ISO 13918 MD",
        source: "ISO 13918:2017 Table 4",
        one_maker: false,
        group: Group::Stud,
        what: What::Stud,
        processes: &["783"],
        materials: STEELS,
        keys: &["d", "pitch", "foot", "plain", "collar_d", "collar_h"],
        proposed: &[],
        rows: &[
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("foot", 5.35), ("plain", 5.5), ("collar_d", 9.0), ("collar_h", 3.5)], L_15_100),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("foot", 7.19), ("plain", 6.0), ("collar_d", 9.9), ("collar_h", 3.0)], L_15_100),
            row("M10", &[("d", 10.0), ("pitch", 1.5), ("foot", 9.03), ("plain", 6.5), ("collar_d", 12.5), ("collar_h", 3.4)], L_15_100),
            row("M12", &[("d", 12.0), ("pitch", 1.75), ("foot", 10.86), ("plain", 7.5), ("collar_d", 14.5), ("collar_h", 4.2)], L_20_100),
            row("M16", &[("d", 16.0), ("pitch", 2.0), ("foot", 14.6), ("plain", 11.0), ("collar_d", 17.8), ("collar_h", 5.8)], L_25_100),
        ],
    },
    // Table 5, PDF pages 18 and 19. `plain` here is y + 2P; the longer studs have a thread length instead (build.rs).
    WeldKind {
        id: "stud_pd",
        name: "Weld Stud PD",
        label: "Weld stud, partially threaded",
        standard: "ISO 13918 PD",
        source: "ISO 13918:2017 Table 5; more lengths of M12 and M16: maker's data sheet",
        one_maker: false,
        group: Group::Stud,
        what: What::Stud,
        processes: &["783"],
        materials: STEELS,
        keys: &["d", "pitch", "foot", "plain", "collar_d", "collar_h"],
        proposed: &[],
        rows: &[
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("foot", 5.35), ("plain", 9.0), ("collar_d", 8.5), ("collar_h", 3.5)], L_15_60),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("foot", 7.19), ("plain", 9.0), ("collar_d", 10.0), ("collar_h", 3.5)], L_20_150),
            row("M10", &[("d", 10.0), ("pitch", 1.5), ("foot", 9.03), ("plain", 9.5), ("collar_d", 12.5), ("collar_h", 4.0)], L_20_160),
            row("M12", &[("d", 12.0), ("pitch", 1.75), ("foot", 10.86), ("plain", 11.5), ("collar_d", 15.5), ("collar_h", 4.5)], L_PD_M12),
            row("M16", &[("d", 16.0), ("pitch", 2.0), ("foot", 14.6), ("plain", 13.5), ("collar_d", 19.5), ("collar_h", 6.0)], L_PD_M16),
            row("M20", &[("d", 20.0), ("pitch", 2.5), ("foot", 18.38), ("plain", 15.5), ("collar_d", 24.5), ("collar_h", 7.0)], L_35_160),
            row("M24", &[("d", 24.0), ("pitch", 3.0), ("foot", 22.05), ("plain", 20.0), ("collar_d", 30.0), ("collar_h", 10.0)], L_50_160),
        ],
    },
    // Table 6, PDF page 20. `plain` from M16 up is the figure before the stroke (the ferrules that are not shallow).
    WeldKind {
        id: "stud_rd",
        name: "Weld Stud RD",
        label: "Weld stud, threaded, reduced shaft",
        standard: "ISO 13918 RD",
        source: "ISO 13918:2017 Table 6",
        one_maker: false,
        group: Group::Stud,
        what: What::Stud,
        processes: &["783"],
        materials: STEELS,
        keys: &["d", "pitch", "foot", "plain", "collar_d", "collar_h"],
        proposed: &[],
        rows: &[
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("foot", 4.7), ("plain", 4.0), ("collar_d", 7.0), ("collar_h", 2.5)], L_15_100),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("foot", 6.2), ("plain", 4.0), ("collar_d", 9.0), ("collar_h", 2.5)], L_15_100),
            row("M10", &[("d", 10.0), ("pitch", 1.5), ("foot", 7.9), ("plain", 5.0), ("collar_d", 11.5), ("collar_h", 3.0)], L_15_100),
            row("M12", &[("d", 12.0), ("pitch", 1.75), ("foot", 9.5), ("plain", 6.0), ("collar_d", 13.5), ("collar_h", 4.0)], L_20_100),
            row("M16", &[("d", 16.0), ("pitch", 2.0), ("foot", 13.2), ("plain", 7.5), ("collar_d", 18.0), ("collar_h", 5.0)], L_25_100),
            row("M20", &[("d", 20.0), ("pitch", 2.5), ("foot", 16.5), ("plain", 9.0), ("collar_d", 23.0), ("collar_h", 6.0)], L_30_100),
            row("M24", &[("d", 24.0), ("pitch", 3.0), ("foot", 20.0), ("plain", 12.0), ("collar_d", 28.0), ("collar_h", 7.0)], L_40_100),
        ],
    },
    // Table 7, PDF page 20: for a length of 20 and more.
    WeldKind {
        id: "stud_ud",
        name: "Weld Stud UD",
        label: "Weld stud, unthreaded",
        standard: "ISO 13918 UD",
        source: "ISO 13918:2017 Table 7",
        one_maker: false,
        group: Group::Stud,
        what: What::Stud,
        processes: &["783"],
        materials: STEELS,
        keys: &["d", "collar_d", "collar_h"],
        proposed: &[],
        rows: &[
            row("6", &[("d", 6.0), ("collar_d", 8.5), ("collar_h", 4.0)], L_20_100),
            row("8", &[("d", 8.0), ("collar_d", 11.0), ("collar_h", 4.0)], L_20_100),
            row("10", &[("d", 10.0), ("collar_d", 13.0), ("collar_h", 4.0)], L_20_100),
            row("12", &[("d", 12.0), ("collar_d", 16.0), ("collar_h", 5.0)], L_20_100),
            row("14.6", &[("d", 14.6), ("collar_d", 18.5), ("collar_h", 6.0)], L_20_100),
            row("16", &[("d", 16.0), ("collar_d", 21.0), ("collar_h", 7.0)], L_20_100),
        ],
    },
    // Table 9, PDF page 22.
    WeldKind {
        id: "stud_id",
        name: "Weld Stud ID",
        label: "Weld stud, internal thread",
        standard: "ISO 13918 ID",
        source: "ISO 13918:2017 Table 9",
        one_maker: false,
        group: Group::Stud,
        what: What::Stud,
        processes: &["783"],
        materials: STEELS,
        keys: &["d", "bore", "pitch", "bore_l", "collar_d", "collar_h"],
        proposed: &[],
        rows: &[
            row("M5 on 10", &[("d", 10.0), ("bore", 5.0), ("pitch", 0.8), ("bore_l", 7.5), ("collar_d", 13.0), ("collar_h", 4.0)], L_15_100),
            row("M6 on 10", &[("d", 10.0), ("bore", 6.0), ("pitch", 1.0), ("bore_l", 9.0), ("collar_d", 13.0), ("collar_h", 4.0)], L_15_100),
            row("M8 on 12", &[("d", 12.0), ("bore", 8.0), ("pitch", 1.25), ("bore_l", 12.0), ("collar_d", 16.0), ("collar_h", 5.0)], L_20_100),
            row("M8 on 14.6", &[("d", 14.6), ("bore", 8.0), ("pitch", 1.25), ("bore_l", 15.0), ("collar_d", 18.5), ("collar_h", 6.0)], L_25_100),
            row("M10 on 14.6", &[("d", 14.6), ("bore", 10.0), ("pitch", 1.5), ("bore_l", 15.0), ("collar_d", 18.5), ("collar_h", 6.0)], L_25_100),
            row("M10 on 16", &[("d", 16.0), ("bore", 10.0), ("pitch", 1.5), ("bore_l", 15.0), ("collar_d", 21.0), ("collar_h", 7.0)], L_25_100),
            row("M12 on 18.38", &[("d", 18.38), ("bore", 12.0), ("pitch", 1.75), ("bore_l", 18.0), ("collar_d", 23.0), ("collar_h", 7.0)], L_30_100),
        ],
    },
    // Table 10, PDF page 23. The least length is about 3 d (its note g). The inch sizes have the lengths of the metric ones beside them.
    WeldKind {
        id: "stud_sd",
        name: "Shear Connector SD",
        label: "Shear connector",
        standard: "ISO 13918 SD",
        source: "ISO 13918:2017 Table 10; lengths: makers' catalogues, ETA-03/0041",
        one_maker: false,
        group: Group::Stud,
        what: What::Stud,
        processes: &["783"],
        materials: STEELS,
        keys: &["d", "head_d", "head_h", "collar_d", "collar_h"],
        proposed: &[],
        rows: &[
            row("9.5", &[("d", 9.5), ("head_d", 19.0), ("head_h", 7.0), ("collar_d", 13.0), ("collar_h", 2.5)], L_SD_10),
            row("10", &[("d", 10.0), ("head_d", 19.0), ("head_h", 7.0), ("collar_d", 13.0), ("collar_h", 2.5)], L_SD_10),
            row("12.7", &[("d", 12.7), ("head_d", 25.0), ("head_h", 8.0), ("collar_d", 17.0), ("collar_h", 3.0)], L_SD_13),
            row("13", &[("d", 13.0), ("head_d", 25.0), ("head_h", 8.0), ("collar_d", 17.0), ("collar_h", 3.0)], L_SD_13),
            row("16", &[("d", 16.0), ("head_d", 32.0), ("head_h", 8.0), ("collar_d", 21.0), ("collar_h", 4.5)], L_SD_16),
            row("19", &[("d", 19.0), ("head_d", 32.0), ("head_h", 10.0), ("collar_d", 23.0), ("collar_h", 6.0)], L_SD_19),
            row("22", &[("d", 22.0), ("head_d", 35.0), ("head_h", 10.0), ("collar_d", 29.0), ("collar_h", 6.0)], L_SD_22),
            row("25", &[("d", 25.0), ("head_d", 40.0), ("head_h", 12.0), ("collar_d", 31.0), ("collar_h", 7.0)], L_SD_25),
            row("25.4", &[("d", 25.4), ("head_d", 41.0), ("head_h", 12.0), ("collar_d", 31.0), ("collar_h", 7.0)], L_SD_25),
        ],
    },
    // Table 11, PDF page 25. M5 and M6 share one cell of lengths there.
    WeldKind {
        id: "stud_ps",
        name: "Weld Stud PS",
        label: "Weld stud, threaded with flange, short-cycle",
        standard: "ISO 13918 PS",
        source: "ISO 13918:2017 Table 11; M12: makers' catalogues",
        one_maker: false,
        group: Group::Stud,
        what: What::Stud,
        processes: &["784"],
        materials: SHORT_CYCLE,
        keys: &["d", "pitch", "flange_d", "flange_h"],
        proposed: &["flange_h"],
        rows: &[
            row("M3", &[("d", 3.0), ("pitch", 0.5), ("flange_d", 4.0), ("flange_h", 1.05)], L_6_20),
            row("M4", &[("d", 4.0), ("pitch", 0.7), ("flange_d", 5.0), ("flange_h", 1.05)], L_8_25),
            row("M5", &[("d", 5.0), ("pitch", 0.8), ("flange_d", 6.0), ("flange_h", 1.05)], L_10_30),
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("flange_d", 7.0), ("flange_h", 1.05)], L_10_30),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("flange_d", 9.0), ("flange_h", 1.1)], L_12_40),
            row("M10", &[("d", 10.0), ("pitch", 1.5), ("flange_d", 11.0), ("flange_h", 1.1)], L_16_40),
            row("M12", &[("d", 12.0), ("pitch", 1.75), ("flange_d", 12.6), ("flange_h", 1.5)], L_PS_M12),
        ],
    },
    // Table 12, PDF page 26.
    WeldKind {
        id: "stud_us",
        name: "Weld Stud US",
        label: "Weld stud, unthreaded with flange, short-cycle",
        standard: "ISO 13918 US",
        source: "ISO 13918:2017 Table 12",
        one_maker: false,
        group: Group::Stud,
        what: What::Stud,
        processes: &["784"],
        materials: SHORT_CYCLE,
        keys: &["d", "flange_d", "flange_h"],
        proposed: &["flange_h"],
        rows: &[
            row("3", &[("d", 3.0), ("flange_d", 4.0), ("flange_h", 1.05)], L_8_40),
            row("4", &[("d", 4.0), ("flange_d", 5.0), ("flange_h", 1.05)], L_8_40),
            row("5", &[("d", 5.0), ("flange_d", 6.0), ("flange_h", 1.05)], L_12_40),
            row("6", &[("d", 6.0), ("flange_d", 7.0), ("flange_h", 1.05)], L_12_40),
            row("7.1", &[("d", 7.1), ("flange_d", 9.0), ("flange_h", 1.1)], L_15_40),
            row("8", &[("d", 8.0), ("flange_d", 9.0), ("flange_h", 1.1)], L_US_8),
        ],
    },
    // Table 13, PDF page 27.
    WeldKind {
        id: "stud_is",
        name: "Weld Stud IS",
        label: "Weld stud, internal thread with flange, short-cycle",
        standard: "ISO 13918 IS",
        source: "ISO 13918:2017 Table 13",
        one_maker: false,
        group: Group::Stud,
        what: What::Stud,
        processes: &["784"],
        materials: SHORT_CYCLE,
        keys: &["d", "bore", "pitch", "bore_l", "flange_d", "flange_h"],
        proposed: &["flange_h"],
        rows: &[
            row("M3 on 5", &[("d", 5.0), ("bore", 3.0), ("pitch", 0.5), ("bore_l", 5.0), ("flange_d", 6.0), ("flange_h", 1.05)], L_10_40),
            row("M4 on 6", &[("d", 6.0), ("bore", 4.0), ("pitch", 0.7), ("bore_l", 6.0), ("flange_d", 7.0), ("flange_h", 1.05)], L_10_40),
            row("M5 on 7.1", &[("d", 7.1), ("bore", 5.0), ("pitch", 0.8), ("bore_l", 6.0), ("flange_d", 9.0), ("flange_h", 1.1)], L_10_40),
            row("M5 on 8", &[("d", 8.0), ("bore", 5.0), ("pitch", 0.8), ("bore_l", 7.5), ("flange_d", 9.0), ("flange_h", 1.1)], L_15_40),
            row("M6 on 8", &[("d", 8.0), ("bore", 6.0), ("pitch", 1.0), ("bore_l", 9.0), ("flange_d", 9.0), ("flange_h", 1.1)], L_15_40),
        ],
    },
    // Table 14, PDF page 29. M5 and M6 share one cell of lengths there.
    WeldKind {
        id: "stud_pt",
        name: "Weld Stud PT",
        label: "Weld stud, threaded with flange, tip ignition",
        standard: "ISO 13918 PT",
        source: "ISO 13918:2017 Table 14; lengths, M2.5, M10 and M12: makers' catalogues",
        one_maker: false,
        group: Group::Stud,
        what: What::Stud,
        processes: &["786"],
        materials: TIP_IGNITION,
        keys: &["d", "pitch", "flange_d", "flange_h"],
        proposed: &["flange_h"],
        rows: &[
            row("M2.5", &[("d", 2.5), ("pitch", 0.45), ("flange_d", 3.6), ("flange_h", 1.05)], L_PT_M25),
            row("M3", &[("d", 3.0), ("pitch", 0.5), ("flange_d", 4.5), ("flange_h", 1.05)], L_PT_M3),
            row("M4", &[("d", 4.0), ("pitch", 0.7), ("flange_d", 5.5), ("flange_h", 1.05)], L_PT_M4),
            row("M5", &[("d", 5.0), ("pitch", 0.8), ("flange_d", 6.5), ("flange_h", 1.05)], L_PT_M5),
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("flange_d", 7.5), ("flange_h", 1.05)], L_PT_M6),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("flange_d", 9.0), ("flange_h", 1.1)], L_PT_M8),
            row("M10", &[("d", 10.0), ("pitch", 1.5), ("flange_d", 10.7), ("flange_h", 1.4)], L_PT_M10),
            row("M12", &[("d", 12.0), ("pitch", 1.75), ("flange_d", 12.6), ("flange_h", 1.5)], L_PT_M12),
        ],
    },
    // Table 15, PDF page 30.
    WeldKind {
        id: "stud_ut",
        name: "Weld Stud UT",
        label: "Weld stud, unthreaded with flange, tip ignition",
        standard: "ISO 13918 UT",
        source: "ISO 13918:2017 Table 15; lengths and 8: makers' catalogues",
        one_maker: false,
        group: Group::Stud,
        what: What::Stud,
        processes: &["786"],
        materials: TIP_IGNITION,
        keys: &["d", "flange_d", "flange_h"],
        proposed: &["flange_h"],
        rows: &[
            row("3", &[("d", 3.0), ("flange_d", 4.5), ("flange_h", 1.05)], L_UT_3),
            row("4", &[("d", 4.0), ("flange_d", 5.5), ("flange_h", 1.05)], L_UT_4),
            row("5", &[("d", 5.0), ("flange_d", 6.5), ("flange_h", 1.05)], L_UT_5),
            row("6", &[("d", 6.0), ("flange_d", 7.5), ("flange_h", 1.05)], L_UT_6),
            row("7.1", &[("d", 7.1), ("flange_d", 9.0), ("flange_h", 1.1)], L_UT_7),
            row("8", &[("d", 8.0), ("flange_d", 9.0), ("flange_h", 1.1)], L_UT_8),
        ],
    },
    // Table 16, PDF page 31.
    WeldKind {
        id: "stud_it",
        name: "Weld Stud IT",
        label: "Weld stud, internal thread with flange, tip ignition",
        standard: "ISO 13918 IT",
        source: "ISO 13918:2017 Table 16; M3 on 6 and M8 on 10.8: makers' catalogues",
        one_maker: false,
        group: Group::Stud,
        what: What::Stud,
        processes: &["786"],
        materials: TIP_IGNITION,
        keys: &["d", "bore", "pitch", "bore_l", "flange_d", "flange_h"],
        proposed: &["flange_h"],
        rows: &[
            row("M3 on 5", &[("d", 5.0), ("bore", 3.0), ("pitch", 0.5), ("bore_l", 5.0), ("flange_d", 6.5), ("flange_h", 1.05)], L_IT),
            row("M3 on 6", &[("d", 6.0), ("bore", 3.0), ("pitch", 0.5), ("bore_l", 5.0), ("flange_d", 7.5), ("flange_h", 1.05)], L_IT_3),
            row("M4 on 6", &[("d", 6.0), ("bore", 4.0), ("pitch", 0.7), ("bore_l", 6.0), ("flange_d", 7.5), ("flange_h", 1.05)], L_IT),
            row("M5 on 7.1", &[("d", 7.1), ("bore", 5.0), ("pitch", 0.8), ("bore_l", 6.0), ("flange_d", 9.0), ("flange_h", 1.1)], L_IT),
            row("M5 on 8", &[("d", 8.0), ("bore", 5.0), ("pitch", 0.8), ("bore_l", 7.5), ("flange_d", 9.0), ("flange_h", 1.1)], L_15_40),
            row("M6 on 8", &[("d", 8.0), ("bore", 6.0), ("pitch", 1.0), ("bore_l", 9.0), ("flange_d", 9.0), ("flange_h", 1.1)], L_15_40),
            row("M8 on 10.8", &[("d", 10.8), ("bore", 8.0), ("pitch", 1.25), ("bore_l", 10.0), ("flange_d", 12.6), ("flange_h", 1.2)], L_IT_8),
        ],
    },
    // The length is the thread above the collar, its steps in no source; `under` is the least the maker gives below it.
    WeldKind {
        id: "stud_collar",
        name: "Collar Stud",
        label: "Collar stud",
        standard: "",
        source: "stud catalogue, 2025",
        one_maker: true,
        group: Group::Stud,
        what: What::Stud,
        // (up to 12 mm short cycle too: ISO 14555:2017 Table A.1)
        processes: &["783", "784"],
        materials: STEELS,
        keys: &["d", "pitch", "foot", "under", "flange_d", "flange_h"],
        proposed: &["len"],
        rows: &[
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("foot", 5.3), ("under", 13.0), ("flange_d", 13.0), ("flange_h", 2.5)], L_10_35),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("foot", 7.1), ("under", 13.0), ("flange_d", 14.0), ("flange_h", 2.5)], L_10_35),
            row("M10", &[("d", 10.0), ("pitch", 1.5), ("foot", 8.9), ("under", 13.0), ("flange_d", 16.0), ("flange_h", 2.5)], L_10_35),
            row("M12", &[("d", 12.0), ("pitch", 1.75), ("foot", 10.8), ("under", 13.0), ("flange_d", 19.0), ("flange_h", 2.5)], L_10_35),
        ],
    },
    // A coarse thread for plastic clips: not a metric one, so no pitch. The double flange is drawn as one.
    WeldKind {
        id: "stud_fir",
        name: "Coarse Thread Stud",
        label: "Coarse thread stud",
        standard: "",
        source: "stud catalogue, 2021",
        one_maker: true,
        group: Group::Stud,
        what: What::Stud,
        processes: &["784"],
        materials: &[COPPER_PLATED, "Steel", "Stainless Steel", "Aluminum"],
        keys: &["d", "foot", "foot_h"],
        proposed: &["foot_h"],
        rows: &[
            row("5", &[("d", 5.0), ("foot", 6.0), ("foot_h", 1.0)], L_9_30),
            row("6", &[("d", 6.0), ("foot", 7.0), ("foot_h", 1.0)], L_18_21),
            row("8", &[("d", 8.0), ("foot", 9.0), ("foot_h", 1.0)], L_18_18),
            row("5 double flange", &[("d", 5.0), ("foot", 8.0), ("foot_h", 1.0)], L_16_25),
            // (page 16: these three in aluminium only)
            row("5 flange 7.5", &[("d", 5.0), ("foot", 7.5), ("foot_h", 1.0)], L_15),
            row("5 flange 9", &[("d", 5.0), ("foot", 9.0), ("foot_h", 1.0)], L_16_8),
            row("6 flange 9", &[("d", 6.0), ("foot", 9.0), ("foot_h", 1.0)], L_19),
        ],
    },
    WeldKind {
        id: "stud_fir_tip",
        name: "Coarse Thread Stud, tip ignition",
        label: "Coarse thread stud, tip ignition",
        standard: "",
        source: "makers' catalogues",
        one_maker: false,
        group: Group::Stud,
        what: What::Stud,
        processes: &["786"],
        materials: &[COPPER_PLATED, "Stainless Steel", "Aluminum"],
        keys: &["d", "foot", "foot_h"],
        proposed: &[],
        rows: &[row("5", &[("d", 5.0), ("foot", 6.5), ("foot_h", 1.1)], L_FIR_TIP)],
    },
    // Named by its length over all; the pin above the collar is always 10.
    WeldKind {
        id: "stud_collar_plain",
        name: "Collar Stud, plain",
        label: "Collar stud, unthreaded",
        standard: "",
        source: "maker's data sheet",
        one_maker: true,
        group: Group::Stud,
        what: What::Stud,
        // (up to 12 mm short cycle too: ISO 14555:2017 Table A.1)
        processes: &["783", "784"],
        materials: STEELS,
        keys: &["d", "under", "flange_d", "flange_h", "collar_d", "collar_h"],
        proposed: &[],
        rows: &[
            row("8x30", &[("d", 8.0), ("under", 17.0), ("flange_d", 14.5), ("flange_h", 3.0), ("collar_d", 11.0), ("collar_h", 4.0)], L_10),
            row("8x40", &[("d", 8.0), ("under", 27.0), ("flange_d", 14.5), ("flange_h", 3.0), ("collar_d", 11.0), ("collar_h", 4.0)], L_10),
            row("8x50", &[("d", 8.0), ("under", 37.0), ("flange_d", 14.5), ("flange_h", 3.0), ("collar_d", 11.0), ("collar_h", 4.0)], L_10),
            row("8x60", &[("d", 8.0), ("under", 47.0), ("flange_d", 14.5), ("flange_h", 3.0), ("collar_d", 11.0), ("collar_h", 4.0)], L_10),
            row("8x70", &[("d", 8.0), ("under", 57.0), ("flange_d", 14.5), ("flange_h", 3.0), ("collar_d", 11.0), ("collar_h", 4.0)], L_10),
            row("8x80", &[("d", 8.0), ("under", 67.0), ("flange_d", 14.5), ("flange_h", 3.0), ("collar_d", 11.0), ("collar_h", 4.0)], L_10),
        ],
    },
    // Grooves across its thread take the paint off a nut's way: no maker prints them, so they are only in the pictures, as `earth_paint`'s. The
    // flanges are those of tip ignition, two makers'; their height is the middle of 0.7 to 1.4 (M8 0.8 to 1.4).
    WeldKind {
        id: "stud_paint",
        name: "Paint Groove Stud",
        label: "Paint groove stud",
        standard: "",
        source: "makers' catalogues",
        one_maker: false,
        group: Group::Stud,
        what: What::Stud,
        processes: &["784", "786"],
        materials: &[COPPER_PLATED, "Steel"],
        keys: &["d", "pitch", "flange_d", "flange_h"],
        proposed: &["flange_h"],
        rows: &[
            row("M5", &[("d", 5.0), ("pitch", 0.8), ("flange_d", 6.5), ("flange_h", 1.05)], L_PAINT),
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("flange_d", 7.5), ("flange_h", 1.05)], L_PAINT),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("flange_d", 9.0), ("flange_h", 1.1)], L_PAINT),
        ],
    },
    // A round bar, not a stud for stud welding: arc welded round its plain end, which is drawn cut square. M14 and M22 and the second lengths are
    // dealers': the edition of 1986 has none.
    WeldKind {
        id: "stud_weld_end",
        name: "Weld-on Threaded End",
        label: "Weld-on threaded end",
        standard: "DIN 525",
        source: "DIN 525:1986; M14 and M22: dealers' tables",
        one_maker: false,
        group: Group::Stud,
        what: What::Stud,
        processes: &["135"],
        materials: &["Steel"],
        keys: &["d", "pitch", "thread_l"],
        proposed: &[],
        rows: &[
            row("M6", &[("d", 6.0), ("pitch", 1.0), ("thread_l", 35.0)], &[130.0]),
            row("M8", &[("d", 8.0), ("pitch", 1.25), ("thread_l", 40.0)], &[140.0]),
            row("M10", &[("d", 10.0), ("pitch", 1.5), ("thread_l", 45.0)], &[150.0]),
            row("M12", &[("d", 12.0), ("pitch", 1.75), ("thread_l", 55.0)], &[170.0]),
            row("M14", &[("d", 14.0), ("pitch", 2.0), ("thread_l", 60.0)], &[180.0]),
            row("M16", &[("d", 16.0), ("pitch", 2.0), ("thread_l", 65.0)], &[190.0, 200.0]),
            row("M20", &[("d", 20.0), ("pitch", 2.5), ("thread_l", 75.0)], &[210.0, 220.0]),
            row("M22", &[("d", 22.0), ("pitch", 2.5), ("thread_l", 80.0)], &[220.0]),
            row("M24", &[("d", 24.0), ("pitch", 3.0), ("thread_l", 85.0)], &[230.0]),
            row("M30", &[("d", 30.0), ("pitch", 3.5), ("thread_l", 105.0)], &[270.0]),
            row("M36", &[("d", 36.0), ("pitch", 4.0), ("thread_l", 125.0)], &[310.0]),
            row("M42", &[("d", 42.0), ("pitch", 4.5), ("thread_l", 145.0)], &[350.0]),
            row("M48", &[("d", 48.0), ("pitch", 5.0), ("thread_l", 165.0)], &[390.0]),
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn found(id: &str, size: &str) -> &'static Row {
        KINDS.iter().find(|k| k.id == id).unwrap().rows.iter().find(|r| r.size == size).unwrap()
    }

    fn dim(id: &str, size: &str, key: &str) -> f64 {
        found(id, size).dims.iter().find(|(k, _)| *k == key).unwrap().1
    }

    /// Nineteen kinds; each size once, with all the kind's keys, every figure above zero, its lengths rising.
    #[test]
    fn weld_on_stud_tables_are_whole_w903() {
        assert_eq!(KINDS.len(), 19);
        for (i, k) in KINDS.iter().enumerate() {
            assert!(KINDS[..i].iter().all(|other| other.id != k.id), "{} twice", k.id);
            assert!(k.proposed.iter().all(|p| *p == "len" || k.keys.contains(p)), "{}", k.id);
            for (j, r) in k.rows.iter().enumerate() {
                assert!(k.rows[..j].iter().all(|other| other.size != r.size), "{} {} twice", k.id, r.size);
                assert_eq!(r.dims.iter().map(|(key, _)| *key).collect::<Vec<_>>(), k.keys, "{} {}", k.id, r.size);
                assert!(r.dims.iter().all(|(_, v)| *v > 0.0), "{} {}", k.id, r.size);
                assert!(!r.lengths.is_empty() && r.lengths.windows(2).all(|w| w[0] < w[1]), "{} {}", k.id, r.size);
            }
        }
    }

    /// Read off the pages: PT M8 (Table 14) flange 9; FD M12 (Table 3) collar 16 x 5 from
    /// 25; MD M16 (Table 4) foot 14.6; SD 19 (Table 10) head 32 x 10, from 3 x 19 = 57, so 60; M10 on 16 (Table 9).
    #[test]
    fn weld_on_stud_sizes_are_the_standards_w903() {
        assert_eq!(dim("stud_pt", "M8", "flange_d"), 9.0);
        assert_eq!((dim("stud_fd", "M12", "collar_d"), dim("stud_fd", "M12", "collar_h")), (16.0, 5.0));
        assert_eq!(found("stud_fd", "M12").lengths[0], 25.0);
        assert_eq!(dim("stud_md", "M16", "foot"), 14.6);
        assert_eq!((dim("stud_sd", "19", "head_d"), dim("stud_sd", "19", "head_h")), (32.0, 10.0));
        assert_eq!(found("stud_sd", "19").lengths[0], 60.0);
        assert_eq!((dim("stud_id", "M10 on 16", "bore_l"), dim("stud_id", "M10 on 16", "collar_d")), (15.0, 21.0));
    }

    /// Two makers of three: M8 to 50, M6 to 60; M3 has no 35, but 40; plain 3 ends at 25 and plain 4 at 35. Shear connectors go
    /// past 160 in steps of 25: 19 and 22 to 350. The collar stud's lengths are told to be proposed.
    #[test]
    fn weld_on_tip_ignition_lengths_are_those_two_makers_list() {
        assert_eq!(found("stud_pt", "M8").lengths, [12.0, 15.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0]);
        assert!(found("stud_pt", "M6").lengths.ends_with(&[50.0, 55.0, 60.0]));
        assert!(found("stud_pt", "M3").lengths.ends_with(&[30.0, 40.0]));
        let last = |size: &str| found("stud_ut", size).lengths.last().copied();
        assert_eq!(["3", "4", "5", "6"].map(last), [Some(25.0), Some(35.0), Some(50.0), Some(50.0)]);
        assert_eq!(["19", "22"].map(|size| found("stud_sd", size).lengths.last().copied()), [Some(350.0); 2]);
        assert_eq!(KINDS.iter().find(|k| k.id == "stud_collar").unwrap().proposed, ["len"]);
    }

    /// The smallest and the largest a maker prints for tip ignition, and the ends of DIN 525's table.
    #[test]
    fn weld_on_studs_go_past_the_standards_sizes() {
        let [small, large] = ["M2.5", "M12"].map(|size| [dim("stud_pt", size, "pitch"), dim("stud_pt", size, "flange_d")]);
        assert_eq!([small, large], [[0.45, 3.6], [1.75, 12.6]]);
        assert_eq!(dim("stud_pt", "M10", "flange_d"), 10.7);
        assert_eq!(
            ["M6", "M48"].map(|size| (dim("stud_weld_end", size, "thread_l"), found("stud_weld_end", size).lengths[0])),
            [(35.0, 130.0), (165.0, 390.0)]
        );
    }
}
