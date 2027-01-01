//! The families added for the rest of the fastener types: nuts, slotted and low head screws, studs,
//! tooth washers, retaining rings, keys, pins and roller bearings. Dimensions are the standards' as
//! published by fasten.it and Westfield Fasteners, and in bd_warehouse (Apache-2.0).
//!
//! Simplified shapes: a lock nut's nylon collar, a circlip's gap and a wing nut's wings are plain
//! stand-ins, and a bearing is its envelope ring.

use serde_json::{Value, json};

use super::{Head, Shape, cyl, fix_all, metric, run};
use crate::{Result, Session};
use cad_geom::det::DetMath;

/// DIN 985: (size, across flats s, total height h, thread height m).
const LOCK_NUT: &[(&str, f64, f64, f64)] = &[
    ("M3", 5.0, 4.0, 2.4),
    ("M4", 7.0, 5.0, 2.9),
    ("M5", 8.0, 5.0, 3.2),
    ("M6", 10.0, 6.0, 4.0),
    ("M8", 13.0, 8.0, 5.5),
    ("M10", 17.0, 10.0, 6.5),
    ("M12", 19.0, 12.0, 8.0),
    ("M14", 22.0, 14.0, 9.5),
    ("M16", 24.0, 16.0, 10.5),
    ("M18", 27.0, 18.5, 13.0),
    ("M20", 30.0, 20.0, 14.0),
    ("M22", 32.0, 22.0, 15.0),
    ("M24", 36.0, 24.0, 15.0),
    ("M27", 41.0, 27.0, 17.0),
    ("M30", 46.0, 30.0, 19.0),
    ("M33", 50.0, 33.0, 22.0),
    ("M36", 55.0, 36.0, 25.0),
];

/// DIN 1587: (size, s, hexagon height m, total height h, dome diameter dk).
const CAP_NUT: &[(&str, f64, f64, f64, f64)] = &[
    ("M4", 7.0, 4.1, 8.0, 6.5),
    ("M5", 8.0, 5.4, 10.0, 7.5),
    ("M6", 10.0, 6.0, 12.0, 9.5),
    ("M8", 13.0, 8.5, 15.0, 12.5),
    ("M10", 16.0, 10.0, 18.0, 15.0),
    ("M12", 18.0, 11.7, 22.0, 17.0),
    ("M14", 21.0, 13.0, 25.0, 20.0),
    ("M16", 24.0, 16.0, 28.0, 23.0),
    ("M18", 27.0, 18.7, 32.0, 26.0),
    ("M20", 30.0, 19.7, 34.0, 28.0),
    ("M22", 34.0, 22.7, 39.0, 33.0),
    ("M24", 36.0, 23.5, 42.0, 34.0),
];

/// DIN 557: (size, s, height m).
const SQUARE_NUT: &[(&str, f64, f64)] =
    &[("M5", 8.0, 4.0), ("M6", 10.0, 5.0), ("M8", 13.0, 6.5), ("M10", 17.0, 8.0), ("M12", 19.0, 10.0), ("M16", 24.0, 13.0)];

/// DIN 315: (size, hub diameter, wing span e, height h, wing thickness g, hub height m).
const WING_NUT: &[(&str, f64, f64, f64, f64, f64)] = &[
    ("M4", 8.0, 20.0, 10.5, 1.9, 4.6),
    ("M5", 11.0, 26.0, 13.0, 2.3, 6.5),
    ("M6", 13.0, 33.0, 17.0, 2.3, 8.0),
    ("M8", 16.0, 39.0, 20.0, 2.8, 10.0),
    ("M10", 20.0, 51.0, 25.0, 4.4, 12.0),
    ("M12", 23.0, 65.0, 35.5, 4.9, 14.0),
    ("M16", 29.0, 73.0, 37.5, 6.4, 17.0),
    ("M20", 35.0, 90.0, 46.5, 6.9, 21.0),
    ("M24", 44.0, 110.0, 56.5, 9.4, 25.0),
];

/// DIN 1665: (size, s, head height k, flange diameter dc, flange thickness c).
const FLANGE_BOLT: &[(&str, f64, f64, f64, f64)] = &[
    ("M5", 8.0, 5.8, 11.8, 1.0),
    ("M6", 10.0, 6.6, 14.2, 1.1),
    ("M8", 13.0, 8.1, 18.0, 1.2),
    ("M10", 16.0, 10.4, 22.3, 1.5),
    ("M12", 18.0, 11.8, 26.6, 1.8),
    ("M14", 21.0, 13.7, 30.5, 2.1),
    ("M16", 24.0, 15.4, 35.0, 2.4),
    ("M20", 30.0, 18.9, 43.0, 3.0),
];

/// ISO 1207: (size, dk, k, slot width n, slot depth t).
const CHEESE: &[(&str, f64, f64, f64, f64)] = &[
    ("M1.6", 3.0, 1.1, 0.6, 0.45),
    ("M2", 3.8, 1.4, 0.7, 0.6),
    ("M2.5", 4.5, 1.8, 0.8, 0.7),
    ("M3", 5.5, 2.0, 1.0, 0.85),
    ("M3.5", 6.0, 2.4, 1.2, 1.0),
    ("M4", 7.0, 2.6, 1.51, 1.1),
    ("M5", 8.5, 3.3, 1.51, 1.3),
    ("M6", 10.0, 3.9, 1.91, 1.6),
    ("M8", 13.0, 5.0, 2.31, 2.0),
    ("M10", 16.0, 6.0, 2.81, 2.4),
];

/// ISO 2009: (size, dk, k, n, t).
const SLOT_CSK: &[(&str, f64, f64, f64, f64)] = &[
    ("M1.6", 3.0, 1.0, 0.4, 0.32),
    ("M2", 3.8, 1.2, 0.5, 0.4),
    ("M2.5", 4.7, 1.5, 0.6, 0.5),
    ("M3", 5.5, 1.65, 0.8, 0.6),
    ("M3.5", 7.3, 2.35, 1.0, 0.9),
    ("M4", 8.4, 2.7, 1.2, 1.0),
    ("M5", 9.3, 2.7, 1.2, 1.1),
    ("M6", 11.3, 3.3, 1.6, 1.2),
    ("M8", 15.8, 4.65, 2.0, 1.8),
    ("M10", 18.3, 5.0, 2.5, 2.0),
];

/// DIN 7984: (size, dk, k, socket s, socket depth t).
const LOW_HEAD: &[(&str, f64, f64, f64, f64)] = &[
    ("M3", 5.5, 2.0, 2.0, 1.5),
    ("M4", 7.0, 2.8, 2.5, 2.3),
    ("M5", 8.5, 3.5, 3.0, 2.7),
    ("M6", 10.0, 4.0, 4.0, 3.0),
    ("M8", 13.0, 5.0, 5.0, 3.8),
    ("M10", 16.0, 6.0, 7.0, 4.5),
    ("M12", 18.0, 7.0, 8.0, 5.0),
    ("M14", 21.0, 8.0, 10.0, 5.3),
    ("M16", 24.0, 9.0, 12.0, 5.5),
    ("M18", 27.0, 10.0, 12.0, 6.5),
    ("M20", 30.0, 11.0, 14.0, 7.5),
    ("M22", 33.0, 12.0, 14.0, 8.0),
    ("M24", 36.0, 13.0, 17.0, 8.0),
];

/// DIN 6797 J: (size, inner d1, outer d2, thickness h, teeth).
const TOOTH: &[(&str, f64, f64, f64, f64)] = &[
    ("M2", 2.2, 4.5, 0.3, 6.0),
    ("M2.5", 2.7, 5.5, 0.3, 6.0),
    ("M3", 3.2, 6.0, 0.4, 6.0),
    ("M3.5", 3.7, 7.0, 0.4, 6.0),
    ("M4", 4.3, 8.0, 0.5, 8.0),
    ("M5", 5.3, 10.0, 0.6, 8.0),
    ("M6", 6.4, 11.0, 0.7, 8.0),
    ("M7", 7.4, 12.5, 0.8, 8.0),
    ("M8", 8.4, 15.0, 0.8, 8.0),
    ("M10", 10.5, 18.0, 0.9, 9.0),
    ("M12", 13.0, 20.5, 1.0, 10.0),
    ("M14", 15.0, 24.0, 1.0, 10.0),
    ("M16", 17.0, 26.0, 1.2, 12.0),
    ("M18", 19.0, 30.0, 1.4, 12.0),
    ("M20", 21.0, 33.0, 1.4, 12.0),
    ("M22", 23.0, 36.0, 1.5, 14.0),
    ("M24", 25.0, 38.0, 1.5, 14.0),
    ("M27", 28.0, 44.0, 1.6, 14.0),
    ("M30", 31.0, 48.0, 1.6, 14.0),
];

/// DIN 471: (shaft d1, thickness s, free inner diameter d3, radial width b).
const CIRCLIP_EXT: &[(&str, f64, f64, f64)] = &[
    ("3", 0.4, 2.7, 0.8),
    ("4", 0.4, 3.7, 0.9),
    ("5", 0.6, 4.7, 1.1),
    ("6", 0.7, 5.6, 1.3),
    ("7", 0.8, 6.5, 1.4),
    ("8", 0.8, 7.4, 1.5),
    ("9", 1.0, 8.4, 1.7),
    ("10", 1.0, 9.3, 1.8),
    ("11", 1.0, 10.2, 1.8),
    ("12", 1.0, 11.0, 1.8),
    ("13", 1.0, 11.9, 2.0),
    ("14", 1.0, 12.9, 2.1),
    ("15", 1.0, 13.8, 2.2),
    ("16", 1.0, 14.7, 2.2),
    ("17", 1.0, 15.7, 2.3),
    ("18", 1.2, 16.5, 2.4),
    ("19", 1.2, 17.5, 2.5),
    ("20", 1.2, 18.5, 2.6),
    ("21", 1.2, 19.5, 2.7),
    ("22", 1.2, 20.5, 2.8),
    ("24", 1.2, 22.2, 3.0),
    ("25", 1.2, 23.2, 3.0),
    ("26", 1.2, 24.2, 3.1),
    ("28", 1.5, 25.9, 3.2),
    ("29", 1.5, 26.9, 3.4),
    ("30", 1.5, 27.9, 3.5),
    ("32", 1.5, 29.6, 3.6),
    ("34", 1.5, 31.5, 3.8),
    ("35", 1.5, 32.2, 3.9),
    ("36", 1.75, 33.2, 4.0),
    ("38", 1.75, 35.2, 4.2),
    ("40", 1.75, 36.5, 4.4),
    ("42", 1.75, 38.5, 4.5),
    ("45", 1.75, 41.5, 4.7),
    ("48", 2.0, 44.5, 5.0),
    ("50", 2.0, 45.8, 5.1),
    ("52", 2.0, 47.8, 5.2),
    ("55", 2.0, 50.8, 5.4),
    ("56", 2.0, 51.8, 5.5),
    ("58", 2.0, 53.8, 5.6),
    ("60", 2.0, 55.8, 5.8),
    ("62", 2.0, 57.8, 6.0),
    ("63", 2.0, 58.8, 6.2),
    ("65", 2.5, 60.8, 6.3),
    ("68", 2.5, 63.5, 6.2),
    ("70", 2.5, 65.5, 6.6),
    ("72", 2.5, 67.5, 6.8),
    ("75", 2.5, 70.5, 7.0),
    ("78", 2.5, 73.5, 7.3),
    ("80", 2.5, 74.5, 7.4),
    ("82", 2.5, 76.5, 7.6),
    ("85", 3.0, 79.5, 7.8),
    ("88", 3.0, 82.5, 8.0),
    ("90", 3.0, 84.5, 8.2),
    ("95", 3.0, 89.5, 8.6),
    ("100", 3.0, 94.5, 9.0),
];

/// DIN 472: (bore d1, thickness s, free outer diameter d3, radial width b).
const CIRCLIP_INT: &[(&str, f64, f64, f64)] = &[
    ("8", 0.8, 8.7, 1.1),
    ("9", 0.8, 9.8, 1.3),
    ("10", 1.0, 10.8, 1.4),
    ("11", 1.0, 11.8, 1.5),
    ("12", 1.0, 13.0, 1.7),
    ("13", 1.0, 14.1, 1.8),
    ("14", 1.0, 15.1, 1.9),
    ("15", 1.0, 16.2, 2.0),
    ("16", 1.0, 17.3, 2.0),
    ("17", 1.0, 18.3, 2.1),
    ("18", 1.0, 19.5, 2.2),
    ("19", 1.0, 20.5, 2.2),
    ("20", 1.0, 21.5, 2.3),
    ("21", 1.0, 22.5, 2.4),
    ("22", 1.0, 23.5, 2.5),
    ("24", 1.2, 25.9, 2.6),
    ("25", 1.2, 26.9, 2.7),
    ("26", 1.2, 27.9, 2.8),
    ("28", 1.2, 30.1, 2.9),
    ("30", 1.2, 32.1, 3.0),
    ("31", 1.2, 33.4, 3.2),
    ("32", 1.2, 34.4, 3.2),
    ("34", 1.5, 36.5, 3.3),
    ("35", 1.5, 37.8, 3.4),
    ("36", 1.5, 38.8, 3.5),
    ("37", 1.5, 39.8, 3.6),
    ("38", 1.5, 40.8, 3.7),
    ("40", 1.75, 43.5, 3.9),
    ("42", 1.75, 45.5, 4.1),
    ("45", 1.75, 48.5, 4.3),
    ("47", 1.75, 50.5, 4.4),
    ("48", 1.75, 51.5, 4.5),
    ("50", 2.0, 54.2, 4.6),
    ("52", 2.0, 56.2, 4.7),
    ("55", 2.0, 59.2, 5.0),
    ("56", 2.0, 60.2, 5.1),
    ("58", 2.0, 62.2, 5.2),
    ("60", 2.0, 64.2, 5.4),
    ("62", 2.0, 66.2, 5.5),
    ("63", 2.0, 67.2, 5.6),
    ("65", 2.5, 69.2, 5.8),
    ("68", 2.5, 72.5, 6.1),
    ("70", 2.5, 74.5, 6.2),
    ("72", 2.5, 76.6, 6.4),
    ("75", 2.5, 79.5, 6.6),
    ("78", 2.5, 82.5, 6.8),
    ("80", 2.5, 85.5, 7.0),
    ("82", 3.0, 87.5, 7.0),
    ("85", 3.0, 90.5, 7.2),
    ("88", 3.0, 93.5, 7.4),
    ("90", 3.0, 95.55, 7.6),
    ("92", 3.0, 97.5, 7.8),
    ("95", 3.0, 100.5, 8.1),
    ("98", 3.0, 103.5, 8.3),
    ("100", 3.0, 105.5, 8.4),
];

/// DIN 6799: (groove diameter d2, thickness s, opening a, outer diameter d3, d2 again).
const E_CLIP: &[(&str, f64, f64, f64, f64)] = &[
    ("0.8", 0.2, 0.58, 2.25, 0.8),
    ("1.2", 0.3, 1.01, 3.25, 1.2),
    ("1.5", 0.4, 1.25, 4.25, 1.5),
    ("1.9", 0.5, 1.61, 4.8, 1.9),
    ("2.3", 0.6, 1.94, 6.3, 2.3),
    ("3.2", 0.6, 2.7, 7.3, 3.2),
    ("4", 0.7, 3.34, 9.3, 4.0),
    ("5", 0.7, 4.11, 11.3, 5.0),
    ("6", 0.7, 5.26, 12.3, 6.0),
    ("7", 0.9, 5.84, 14.3, 7.0),
    ("8", 1.0, 6.52, 16.3, 8.0),
    ("9", 1.1, 7.63, 18.8, 9.0),
    ("10", 1.2, 8.32, 20.4, 10.0),
    ("12", 1.3, 10.45, 23.4, 12.0),
    ("15", 1.5, 12.61, 29.4, 15.0),
    ("19", 1.75, 15.92, 37.6, 19.0),
    ("24", 2.0, 21.88, 44.6, 24.0),
    ("30", 2.5, 25.8, 52.6, 30.0),
];

/// DIN 6885 form A: (b x h, width b, height h).
const KEY: &[(&str, f64, f64)] = &[
    ("2x2", 2.0, 2.0),
    ("3x3", 3.0, 3.0),
    ("4x4", 4.0, 4.0),
    ("5x5", 5.0, 5.0),
    ("6x6", 6.0, 6.0),
    ("8x7", 8.0, 7.0),
    ("10x8", 10.0, 8.0),
    ("12x8", 12.0, 8.0),
    ("14x9", 14.0, 9.0),
];

/// ISO 8752: (nominal size, diameter before insertion, wall s).
const SPRING_PIN: &[(&str, f64, f64)] = &[
    ("1", 1.3, 0.2),
    ("1.5", 1.8, 0.3),
    ("2", 2.4, 0.4),
    ("2.5", 2.9, 0.5),
    ("3", 3.5, 0.6),
    ("3.5", 4.0, 0.75),
    ("4", 4.6, 0.8),
    ("4.5", 5.1, 1.0),
    ("5", 5.6, 1.0),
    ("6", 6.7, 1.2),
    ("8", 8.8, 1.5),
    ("10", 10.8, 2.0),
    ("12", 12.8, 2.5),
    ("13", 13.8, 2.5),
    ("14", 14.8, 3.0),
    ("16", 16.8, 3.0),
    ("18", 18.9, 3.5),
    ("20", 20.9, 4.0),
    ("25", 25.9, 5.0),
    ("30", 30.9, 6.0),
    ("35", 35.9, 7.0),
    ("40", 40.9, 7.5),
    ("45", 45.9, 8.5),
    ("50", 50.9, 9.5),
];

/// ISO 2341 form A, no split pin hole: (size, d, head diameter dk, head height k).
const CLEVIS: &[(&str, f64, f64, f64)] = &[
    ("3", 3.0, 5.0, 1.0),
    ("4", 4.0, 6.0, 1.0),
    ("5", 5.0, 8.0, 1.6),
    ("6", 6.0, 10.0, 2.0),
    ("8", 8.0, 14.0, 3.0),
    ("10", 10.0, 18.0, 4.0),
    ("12", 12.0, 20.0, 4.0),
    ("14", 14.0, 22.0, 4.0),
    ("16", 16.0, 25.0, 4.5),
    ("18", 18.0, 28.0, 5.0),
    ("20", 20.0, 30.0, 5.0),
    ("22", 22.0, 33.0, 5.0),
    ("24", 24.0, 36.0, 6.3),
    ("27", 27.0, 40.0, 6.3),
    ("30", 30.0, 44.0, 8.0),
    ("36", 36.0, 50.0, 8.0),
    ("40", 40.0, 55.0, 8.0),
    ("50", 50.0, 66.0, 9.0),
    ("60", 60.0, 78.0, 12.0),
];

/// Angular contact ball bearings, ISO 15 envelope: (designation, bore, outer, width).
const ANGULAR: &[(&str, f64, f64, f64)] = &[
    ("7200 BECBP", 10.0, 30.0, 9.0),
    ("7201 BECBP", 12.0, 32.0, 10.0),
    ("7301 BECBP", 12.0, 37.0, 12.0),
    ("7202 BECBP", 15.0, 35.0, 11.0),
    ("7302 BECBP", 15.0, 42.0, 13.0),
    ("7203 BECBM", 17.0, 40.0, 12.0),
    ("7303 BECBP", 17.0, 47.0, 14.0),
    ("7304 BECBPH", 20.0, 52.0, 15.0),
    ("7305 BECBPH", 25.0, 62.0, 17.0),
];

/// Cylindrical roller bearings, ISO 15 envelope: (designation, bore, outer, width).
const CYLINDRICAL: &[(&str, f64, f64, f64)] = &[
    ("NJ 202 ECP", 15.0, 35.0, 11.0),
    ("NJ 203 ECP", 17.0, 40.0, 12.0),
    ("NJ 2203 ECP", 17.0, 40.0, 16.0),
    ("NJ 303 ECP", 17.0, 47.0, 14.0),
    ("NJ 204 ECP", 20.0, 47.0, 14.0),
    ("NJ 2204 ECP", 20.0, 47.0, 18.0),
    ("NU 304 ECP", 20.0, 52.0, 15.0),
    ("NJ 2304 ECP", 20.0, 52.0, 21.0),
    ("NU 205 ECP", 25.0, 52.0, 15.0),
];

/// Tapered roller bearings, ISO 355 envelope: (designation, bore, outer, total width T).
const TAPERED: &[(&str, f64, f64, f64)] = &[
    ("30302 J2", 15.0, 42.0, 14.25),
    ("30203 J2", 17.0, 40.0, 13.25),
    ("30303 J2", 17.0, 47.0, 15.25),
    ("32303 J2/Q", 17.0, 47.0, 20.25),
    ("32004 X/Q", 20.0, 42.0, 15.0),
    ("30204 J2/Q", 20.0, 47.0, 15.25),
    ("30304 J2/Q", 20.0, 52.0, 16.25),
    ("32304 J2/Q", 20.0, 52.0, 22.25),
    ("320/22 X", 22.0, 44.0, 15.0),
    ("32005 X/Q", 25.0, 47.0, 15.0),
    ("30205 J2/Q", 25.0, 52.0, 16.25),
    ("32205 BJ2/Q", 25.0, 52.0, 19.25),
    ("33205/Q", 25.0, 52.0, 22.0),
    ("30305 J2/Q", 25.0, 62.0, 18.25),
    ("32305 J2", 25.0, 62.0, 25.25),
    ("320/28 X/Q", 28.0, 52.0, 16.0),
    ("302/28 J2", 28.0, 58.0, 17.25),
    ("322/28 BJ2/Q", 28.0, 58.0, 20.25),
    ("32006 X/Q", 30.0, 55.0, 17.0),
    ("30206 J2/Q", 30.0, 62.0, 17.25),
    ("32206 BJ2/QCL7CVA606", 30.0, 62.0, 21.25),
    ("32206 J2/Q", 30.0, 62.0, 21.25),
    ("33206/Q", 30.0, 62.0, 25.0),
    ("30306 J2/Q", 30.0, 72.0, 20.75),
    ("32306 J2/Q", 30.0, 72.0, 28.75),
    ("JL 26749 F/710", 32.0, 53.0, 14.5),
    ("320/32 X/Q", 32.0, 58.0, 17.0),
];

/// A shape of one of these families that the other parts' shapes don't cover.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Extra {
    SquareNut {
        d: f64,
        pitch: f64,
        s: f64,
        m: f64,
    },
    /// DIN 985: a hexagon to halfway between the thread height and the total height, and a round
    /// collar above it for the nylon insert.
    LockNut {
        d: f64,
        pitch: f64,
        s: f64,
        h: f64,
        m: f64,
    },
    CapNut {
        d: f64,
        pitch: f64,
        s: f64,
        m: f64,
        h: f64,
        dk: f64,
    },
    WingNut {
        d: f64,
        pitch: f64,
        hub: f64,
        e: f64,
        h: f64,
        g: f64,
        m: f64,
    },
    /// A ring z0…z1 with `slots` radial slots `gap` wide cut out to `reach` from the axis: a
    /// circlip, an E-clip, a spring pin, a tooth washer. `len` is set for the pin.
    Cut {
        d_in: f64,
        d_out: f64,
        z0: f64,
        z1: f64,
        gap: f64,
        reach: f64,
        slots: u32,
        len: Option<f64>,
    },
    /// A parallel key with round ends, along x, z 0…h.
    Key {
        b: f64,
        h: f64,
        len: f64,
    },
}

impl Extra {
    pub(super) fn len(&self) -> Option<f64> {
        match *self {
            Extra::Cut { len, .. } => len,
            Extra::Key { len, .. } => Some(len),
            _ => None,
        }
    }

    /// The length and pitch of a nut's thread.
    pub(super) fn turns(&self) -> Option<(f64, f64)> {
        match *self {
            Extra::SquareNut { pitch, m, .. }
            | Extra::LockNut { pitch, m, .. }
            | Extra::CapNut { pitch, m, .. }
            | Extra::WingNut { pitch, m, .. } => Some((m, pitch)),
            _ => None,
        }
    }

    /// A nut's threaded bore.
    pub(super) fn bore(&self) -> Option<f64> {
        match *self {
            Extra::SquareNut { d, .. } | Extra::LockNut { d, .. } | Extra::CapNut { d, .. } | Extra::WingNut { d, .. } => Some(d),
            _ => None,
        }
    }

    /// How far from its axis the flat face it seats on reaches.
    pub(super) fn reach(&self) -> Option<f64> {
        match *self {
            Extra::SquareNut { s, .. } => Some(s / 2.0),
            Extra::LockNut { s, .. } | Extra::CapNut { s, .. } => Some(s / 2.0),
            Extra::WingNut { hub, .. } => Some(hub / 2.0),
            // A tooth washer is a whole ring: the only cut shape with several slots.
            Extra::Cut { d_out, slots, .. } if slots > 1 => Some(d_out / 2.0),
            _ => None,
        }
    }
}

/// The standard lengths of a DIN 6885 key, mm.
const KEY_LENGTHS: [f64; 28] = [
    6.0, 8.0, 10.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0, 25.0, 28.0, 32.0, 36.0, 40.0, 45.0, 50.0, 56.0, 63.0, 70.0, 80.0, 90.0, 100.0, 110.0, 125.0,
    140.0, 160.0, 180.0, 200.0,
];

fn row<T: Copy>(table: &[T], size: &str, key: impl Fn(&T) -> &'static str) -> Option<T> {
    table.iter().find(|r| key(r).eq_ignore_ascii_case(size.trim())).copied()
}

/// The shape of a part of one of these families.
pub(super) fn shape(family: &str, size: &str, length: Option<f64>) -> std::result::Result<Shape, String> {
    let need = |what: &str| format!("no {what} size `{size}` (parts.library lists them)");
    let thread = || metric(size).ok_or_else(|| need("metric"));
    let default = |least: f64| super::first_length(&super::LENGTHS, least);
    let screw =
        |d: f64, pitch: Option<f64>, len: f64, head: Head, socket: Option<(f64, f64)>, tip: f64| Shape::Screw { d, pitch, len, head, socket, tip };
    Ok(match family {
        "square_nut" => {
            let (_, s, m) = row(SQUARE_NUT, size, |r| r.0).ok_or_else(|| need("DIN 557"))?;
            let (d, pitch) = thread()?;
            Shape::Extra(Extra::SquareNut { d, pitch, s, m })
        }
        "lock_nut" => {
            let (_, s, h, m) = row(LOCK_NUT, size, |r| r.0).ok_or_else(|| need("DIN 985"))?;
            let (d, pitch) = thread()?;
            Shape::Extra(Extra::LockNut { d, pitch, s, h, m })
        }
        "cap_nut" => {
            let (_, s, m, h, dk) = row(CAP_NUT, size, |r| r.0).ok_or_else(|| need("DIN 1587"))?;
            let (d, pitch) = thread()?;
            Shape::Extra(Extra::CapNut { d, pitch, s, m, h, dk })
        }
        "wing_nut" => {
            let (_, hub, e, h, g, m) = row(WING_NUT, size, |r| r.0).ok_or_else(|| need("DIN 315"))?;
            let (d, pitch) = thread()?;
            Shape::Extra(Extra::WingNut { d, pitch, hub, e, h, g, m })
        }
        "flange_bolt" => {
            let (_, s, k, dc, c) = row(FLANGE_BOLT, size, |r| r.0).ok_or_else(|| need("DIN 1665"))?;
            let (d, pitch) = thread()?;
            let len = length.unwrap_or_else(|| default(2.5 * d));
            screw(d, Some(pitch), len, Head::Hex { s, k, flange: Some((dc, c)) }, None, super::thread_chamfer(pitch))
        }
        "slotted_cheese_screw" => {
            let (_, dk, k, _, _) = row(CHEESE, size, |r| r.0).ok_or_else(|| need("ISO 1207"))?;
            let (d, pitch) = thread()?;
            let len = length.unwrap_or_else(|| default(2.5 * d));
            screw(d, Some(pitch), len, Head::Round { dk, k, chamfer: 0.0 }, None, super::thread_chamfer(pitch))
        }
        "slotted_countersunk_screw" => {
            let (_, dk, k, _, _) = row(SLOT_CSK, size, |r| r.0).ok_or_else(|| need("ISO 2009"))?;
            let (d, pitch) = thread()?;
            let len = length.unwrap_or_else(|| default(3.0 * d));
            let tip = super::thread_chamfer(pitch);
            if len <= k + tip {
                return Err(format!("a {size} countersunk screw's length counts its head, so it must be over {:.2} mm (it is {len} mm)", k + tip));
            }
            screw(d, Some(pitch), len, Head::Countersunk { dk, k, rim: (k - (dk - d) / 2.0).max(0.0) }, None, tip)
        }
        "low_head_cap_screw" => {
            let (_, dk, k, s, t) = row(LOW_HEAD, size, |r| r.0).ok_or_else(|| need("DIN 7984"))?;
            let (d, pitch) = thread()?;
            let len = length.unwrap_or_else(|| default(2.5 * d));
            screw(d, Some(pitch), len, Head::Round { dk, k, chamfer: super::head_round(d) / 2.0 }, Some((s, t)), super::thread_chamfer(pitch))
        }
        "threaded_rod" => {
            let (d, pitch) =
                super::HEX_NUT.iter().find(|r| r.0.eq_ignore_ascii_case(size.trim())).and_then(|r| metric(r.0)).ok_or_else(|| need("DIN 976"))?;
            let len = length.unwrap_or(1000.0);
            Shape::Rod { d, pitch: Some(pitch), len, socket: None, foot: super::Foot::Flat { chamfer: super::thread_chamfer(pitch) } }
        }
        "clevis_pin" => {
            let (_, d, dk, k) = row(CLEVIS, size, |r| r.0).ok_or_else(|| need("ISO 2341"))?;
            let len = length.unwrap_or_else(|| default(4.0 * d));
            screw(d, None, len, Head::Round { dk, k, chamfer: 0.0 }, None, 0.05 * d)
        }
        "spring_pin" => {
            let (_, outer, wall) = row(SPRING_PIN, size, |r| r.0).ok_or_else(|| need("ISO 8752"))?;
            let len = length.unwrap_or_else(|| default(4.0 * outer));
            Shape::Extra(Extra::Cut {
                d_in: outer - 2.0 * wall,
                d_out: outer,
                z0: -len,
                z1: 0.0,
                gap: 0.8 * wall,
                reach: outer,
                slots: 1,
                len: Some(len),
            })
        }
        "circlip_external" => {
            let (_, t, d3, b) = row(CIRCLIP_EXT, size, |r| r.0).ok_or_else(|| need("DIN 471"))?;
            let d_out = d3 + 2.0 * b;
            Shape::Extra(Extra::Cut { d_in: d3, d_out, z0: 0.0, z1: t, gap: 0.3 * d3, reach: d_out, slots: 1, len: None })
        }
        "circlip_internal" => {
            let (_, t, d3, b) = row(CIRCLIP_INT, size, |r| r.0).ok_or_else(|| need("DIN 472"))?;
            Shape::Extra(Extra::Cut { d_in: d3 - 2.0 * b, d_out: d3, z0: 0.0, z1: t, gap: 0.3 * (d3 - 2.0 * b), reach: d3, slots: 1, len: None })
        }
        "e_clip" => {
            let (_, t, a, d3, d2) = row(E_CLIP, size, |r| r.0).ok_or_else(|| need("DIN 6799"))?;
            Shape::Extra(Extra::Cut { d_in: d2, d_out: d3, z0: 0.0, z1: t, gap: a, reach: d3, slots: 1, len: None })
        }
        "tooth_lock_washer" => {
            let (_, d1, d2, h, n) = row(TOOTH, size, |r| r.0).ok_or_else(|| need("DIN 6797"))?;
            // Gaps between the teeth, a third of each tooth's share of the bore, over the inner
            // 60% of the ring. `n` is a small whole number from the table.
            let gap = std::f64::consts::PI * d1 / (3.0 * n);
            let reach = d1 / 2.0 + 0.3 * (d2 - d1);
            Shape::Extra(Extra::Cut { d_in: d1, d_out: d2, z0: 0.0, z1: h, gap, reach, slots: n as u32, len: None })
        }
        "parallel_key" => {
            let (_, b, h) = row(KEY, size, |r| r.0).ok_or_else(|| need("DIN 6885"))?;
            let len = length.unwrap_or_else(|| super::first_length(&KEY_LENGTHS, 3.0 * b));
            if len <= b {
                return Err(format!("a {size} key has round ends, so it must be longer than it is wide (it is {len} mm)"));
            }
            Shape::Extra(Extra::Key { b, h, len })
        }
        "angular_contact_bearing" | "cylindrical_roller_bearing" | "tapered_roller_bearing" => {
            let (_, d_in, d_out, h) = row(bearings(family), size, |r| r.0).ok_or_else(|| need("bearing"))?;
            Shape::Ring { d_in, d_out, h }
        }
        o => return Err(format!("unknown part family `{o}` (parts.library lists them)")),
    })
}

fn bearings(family: &str) -> &'static [(&'static str, f64, f64, f64)] {
    match family {
        "angular_contact_bearing" => ANGULAR,
        "cylindrical_roller_bearing" => CYLINDRICAL,
        _ => TAPERED,
    }
}

/// A bearing or key size as its table spells it, whatever case it was asked for in.
pub(super) fn listed(family: &str, size: &str) -> Option<String> {
    sizes(family).iter().filter_map(|r| r["size"].as_str()).find(|s| s.eq_ignore_ascii_case(size.trim())).map(str::to_string)
}

/// The standard lengths of one of these families.
pub(super) fn lengths(family: &str) -> Option<Vec<f64>> {
    match family {
        "flange_bolt" | "low_head_cap_screw" => Some(super::SCREW_LENGTHS.to_vec()),
        "slotted_cheese_screw" | "slotted_countersunk_screw" | "spring_pin" | "clevis_pin" => Some(super::LENGTHS.to_vec()),
        "threaded_rod" => Some(vec![1000.0, 2000.0]),
        "parallel_key" => Some(KEY_LENGTHS.to_vec()),
        _ => None,
    }
}

/// The rows `parts.library` lists for one of these families.
pub(super) fn sizes(family: &str) -> Vec<Value> {
    let threaded = |size: &str, mut row: Value| {
        if let (Some((d, pitch)), Some(m)) = (metric(size), row.as_object_mut()) {
            m.insert("d".into(), json!(d));
            m.insert("pitch".into(), json!(pitch));
        }
        row
    };
    match family {
        "square_nut" => SQUARE_NUT.iter().map(|r| threaded(r.0, json!({"size": r.0, "across_flats": r.1, "height": r.2}))).collect(),
        "lock_nut" => LOCK_NUT.iter().map(|r| threaded(r.0, json!({"size": r.0, "across_flats": r.1, "height": r.2}))).collect(),
        "cap_nut" => CAP_NUT.iter().map(|r| threaded(r.0, json!({"size": r.0, "across_flats": r.1, "height": r.3, "head_diameter": r.4}))).collect(),
        "wing_nut" => WING_NUT
            .iter()
            .map(|r| threaded(r.0, json!({"size": r.0, "barrel_diameter": r.1, "wing_span": r.2, "height": r.3, "thickness": r.4})))
            .collect(),
        "flange_bolt" => FLANGE_BOLT
            .iter()
            .map(|r| threaded(r.0, json!({"size": r.0, "across_flats": r.1, "head_height": r.2, "flange_diameter": r.3, "flange_thickness": r.4})))
            .collect(),
        "slotted_cheese_screw" => CHEESE
            .iter()
            .map(|r| threaded(r.0, json!({"size": r.0, "head_diameter": r.1, "head_height": r.2, "slot_width": r.3, "slot_depth": r.4})))
            .collect(),
        "slotted_countersunk_screw" => SLOT_CSK
            .iter()
            .map(|r| threaded(r.0, json!({"size": r.0, "head_diameter": r.1, "head_height": r.2, "slot_width": r.3, "slot_depth": r.4})))
            .collect(),
        "low_head_cap_screw" => LOW_HEAD
            .iter()
            .map(|r| threaded(r.0, json!({"size": r.0, "head_diameter": r.1, "head_height": r.2, "socket": r.3, "socket_depth": r.4})))
            .collect(),
        "threaded_rod" => super::HEX_NUT.iter().map(|r| threaded(r.0, json!({"size": r.0}))).collect(),
        "clevis_pin" => CLEVIS.iter().map(|r| json!({"size": r.0, "d": r.1, "head_diameter": r.2, "head_height": r.3})).collect(),
        "spring_pin" => {
            SPRING_PIN.iter().map(|r| json!({"size": r.0, "d": r.0.parse::<f64>().unwrap_or(r.1), "outer": r.1, "thickness": r.2})).collect()
        }
        "circlip_external" => CIRCLIP_EXT.iter().map(|r| json!({"size": r.0, "thickness": r.1, "inner": r.2, "width": r.3})).collect(),
        "circlip_internal" => CIRCLIP_INT.iter().map(|r| json!({"size": r.0, "thickness": r.1, "outer": r.2, "width": r.3})).collect(),
        "e_clip" => E_CLIP.iter().map(|r| json!({"size": r.0, "thickness": r.1, "opening": r.2, "outer": r.3, "inner": r.4})).collect(),
        "tooth_lock_washer" => TOOTH.iter().map(|r| json!({"size": r.0, "inner": r.1, "outer": r.2, "thickness": r.3})).collect(),
        "parallel_key" => KEY.iter().map(|r| json!({"size": r.0, "width": r.1, "height": r.2})).collect(),
        "angular_contact_bearing" | "cylindrical_roller_bearing" | "tapered_roller_bearing" => {
            bearings(family).iter().map(|r| json!({"size": r.0, "bore": r.1, "outer": r.2, "width": r.3})).collect()
        }
        _ => Vec::new(),
    }
}

fn extrude(s: &mut Session, distance: f64, direction: &str, op: &str, body_name: Option<&str>) -> Result<()> {
    fix_all(s)?;
    run(s, "sketch.finish", json!({}))?;
    run(s, "solid.extrude", json!({"distance": format!("{distance} mm"), "direction": direction, "operation": op, "body_name": body_name}))?;
    Ok(())
}

fn on_xy(s: &mut Session, z: f64) -> Result<()> {
    run(s, "sketch.create", json!({"plane": "XY", "offset": format!("{z} mm")}))?;
    Ok(())
}

fn polygon(s: &mut Session, points: &[[f64; 2]]) -> Result<()> {
    run(s, "sketch.line", json!({"points": points, "closed": true}))?;
    Ok(())
}

/// Build one of the [`Extra`] shapes; nuts get their bore, the caller their thread.
pub(super) fn build(s: &mut Session, shape: Extra, body_name: Option<&str>) -> Result<()> {
    match shape {
        Extra::SquareNut { d, s: across, m, .. } => {
            on_xy(s, 0.0)?;
            run(s, "sketch.polygon.circumscribed", json!({"center": [0, 0], "radius": across / 2.0, "sides": 4}))?;
            extrude(s, m, "positive", "new", body_name)?;
            cyl(s, d, 0.0, m, "cut")?;
        }
        Extra::LockNut { d, s: across, h, m, .. } => {
            let hexagon = (m + h) / 2.0;
            super::hex(s, across, 0.0, hexagon, "new", body_name)?;
            cyl(s, 0.9 * across, hexagon, h, "join")?;
            cyl(s, d, 0.0, h, "cut")?;
        }
        Extra::CapNut { d, s: across, m, h, dk, .. } => {
            super::hex(s, across, 0.0, m, "new", body_name)?;
            // Short of the hexagon, so the dome keeps a wall.
            let r = (dk / 2.0).min(0.95 * (h - m));
            let a = r * std::f64::consts::FRAC_1_SQRT_2;
            super::revolve_domed(s, &[(0.0, h), (0.0, m), (r, m), (r, h - r)], (a, h - r + a), "join", None)?;
            cyl(s, d, 0.0, 0.65 * h, "cut")?;
        }
        Extra::WingNut { d, hub, e, h, g, m, .. } => {
            run(
                s,
                "solid.cylinder",
                json!({"diameter": format!("{hub} mm"), "height": format!("{m} mm"), "base": [0, 0, 0.0], "axis": [0, 0, 1], "operation": "new", "body_name": body_name}),
            )?;
            let (a, b) = (0.4 * hub, e / 2.0);
            run(s, "sketch.create", json!({"plane": "XZ"}))?;
            for side in [1.0, -1.0] {
                // (x, z) is (x, −z) on the XZ plane.
                let wing = [(a, 0.2 * m), (b, 0.55 * h), (b, h), (0.7 * b, h), (a, m)];
                polygon(s, &wing.map(|(x, z)| [side * x, -z]))?;
            }
            extrude(s, g, "symmetric", "join", None)?;
            cyl(s, d, 0.0, h, "cut")?;
        }
        Extra::Cut { d_in, d_out, z0, z1, gap, reach, slots, .. } => {
            let (ri, ro) = (d_in / 2.0, d_out / 2.0);
            super::revolve_points(s, [(ri, z0), (ro, z0), (ro, z1), (ri, z1)], "new", body_name)?;
            // One slot starts at the axis; several start inside the bore, clear of each other.
            let from = if slots > 1 { 0.5 * ri } else { 0.0 };
            on_xy(s, z1)?;
            let w = gap / 2.0;
            for i in 0..slots {
                let turn = std::f64::consts::TAU * f64::from(i) / f64::from(slots);
                let (sin, cos) = (turn.det_sin(), turn.det_cos());
                let corners = [(from, -w), (reach, -w), (reach, w), (from, w)];
                polygon(s, &corners.map(|(x, y)| [x * cos - y * sin, x * sin + y * cos]))?;
            }
            extrude(s, z1 - z0, "negative", "cut", None)?;
        }
        Extra::Key { b, h, len } => {
            let (x, r) = ((len - b) / 2.0, b / 2.0);
            on_xy(s, 0.0)?;
            run(s, "sketch.line", json!({"points": [[-x, -r], [x, -r]], "closed": false}))?;
            run(s, "sketch.arc.three_point", json!({"start": [x, -r], "through": [x + r, 0.0], "end": [x, r]}))?;
            run(s, "sketch.line", json!({"points": [[x, r], [-x, r]], "closed": false}))?;
            run(s, "sketch.arc.three_point", json!({"start": [-x, r], "through": [-x - r, 0.0], "end": [-x, -r]}))?;
            extrude(s, h, "positive", "new", body_name)?;
        }
    }
    Ok(())
}

/// What a family built as a plain screw still needs: a flange bolt's flange, a slotted head's slot.
pub(super) fn finish(s: &mut Session, family: &str, shape: &Shape) -> Result<()> {
    let Shape::Screw { d, head, .. } = *shape else { return Ok(()) };
    let size = |d: f64| move |r: &&(&str, f64, f64, f64, f64)| metric(r.0).is_some_and(|m| (m.0 - d).abs() < 1e-9);
    match (family, head) {
        ("flange_bolt", Head::Hex { flange: Some((dc, c)), .. }) => cyl(s, dc, 0.0, c, "join")?,
        ("slotted_cheese_screw", Head::Round { dk, k, .. }) => {
            if let Some(&(_, _, _, n, t)) = CHEESE.iter().find(size(d)) {
                slot(s, dk, n, k, t)?;
            }
        }
        ("slotted_countersunk_screw", Head::Countersunk { dk, .. }) => {
            if let Some(&(_, _, _, n, t)) = SLOT_CSK.iter().find(size(d)) {
                slot(s, dk, n, 0.0, t)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// A slot `n` wide and `t` deep across a head `dk` wide whose top is at `top`.
fn slot(s: &mut Session, dk: f64, n: f64, top: f64, t: f64) -> Result<()> {
    let (x, y) = (dk, n / 2.0);
    on_xy(s, top)?;
    polygon(s, &[[-x, -y], [x, -y], [x, y], [-x, y]])?;
    extrude(s, t, "negative", "cut", None)
}
