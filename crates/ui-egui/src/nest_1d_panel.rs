//! Standalone **1D Profile Nesting Studio** window for structural frames, tubes, beams, and
//! manually entered or CSV-imported linear cut lists.
//!
//! Features:
//! - Separate window from 2D Nesting Studio so sheet and profile jobs never mix.
//! - Multi-stock bar lengths (`6000 mm`, `12000 mm`, custom lengths, reusable workshop remnants)
//!   with per-row enable checkbox, left/right end trims, quantity cap (`0` = unlimited), and price.
//! - Automatic grouping by profile section (`40x40x2`, `IPE 100`, `RHS 80x40x3`, ...).
//! - Saw kerf, reusable remnant threshold, optional miter-angle sharing, `Set / Kit Qty`
//!   multiplier, `mm` / `in` unit toggle, and `Pull from Frame` for open weldment models.
//! - Shop-ready cutting pattern grouping (`P1 (x4): 2450 | 2450 | 1050`) and color-coded visual
//!   bar diagrams showing trim zones, cuts, angles, remnants, and scrap.
//! - CSV import/export and zero-dependency vector A4 Landscape PDF 1.4 report export.

use std::fmt::Write as _;

use egui::{Color32, Pos2, Rect, Stroke, pos2, vec2};
use solidcraft_engine::doc::FeatureKind;
use solidcraft_feature_fabrication::nest_1d::{BarStockSpec, CutPiece, Nest1DOptions, Nest1DResult, NestedBar, nest_profiles_1d};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::ui_kit::{self, Button};

const CURRENCIES: [&str; 3] = ["€", "$", "₺"];

/// One editable stock bar row in the 1D Profile Nesting window.
#[derive(Clone, Debug)]
pub struct StockBarRow {
    pub enabled: bool,
    pub id: String,
    pub length_mm: f64,
    pub trim_left_mm: f64,
    pub trim_right_mm: f64,
    pub quantity: usize,
    pub cost_per_bar: f64,
    pub is_remnant: bool,
}

/// One official EN 10219 / EN 10365 structural steel profile entry.
struct StandardProfile {
    /// Official accepted designation (e.g. `"SHS 250x250x8"`, `"IPE 360"`).
    name: &'static str,
    /// Standard code (`"EN 10219"`, `"EN 10365"`).
    standard: &'static str,
    /// Profile family hint (`"SHS"`, `"RHS"`, `"CHS"`, `"IPE"`, `"HEA"`, `"HEB"`).
    family: &'static str,
    /// Larger outer cross-section dimension (mm).
    h_mm: f64,
    /// Smaller outer cross-section dimension (mm).
    b_mm: f64,
    /// Wall thickness (or `tw/tf` for open beams).
    thickness_label: &'static str,
    /// Official linear mass (kg/m, density 7850 kg/m³).
    kg_per_m: f64,
}

/// Selectable standard profile catalog library used when scanning STEP assemblies.
const STANDARD_LIBRARIES: [&str; 5] = ["All", "EN / DIN", "AISC / ASTM", "GOST", "JIS"];

/// Checks whether a catalog entry belongs to the selected standard library index.
fn profile_in_library(sp: &StandardProfile, lib_idx: usize) -> bool {
    match lib_idx {
        1 => sp.standard.starts_with("EN "),
        2 => sp.standard.starts_with("AISC") || sp.standard.starts_with("ASTM"),
        3 => sp.standard.starts_with("GOST"),
        4 => sp.standard.starts_with("JIS"),
        _ => true,
    }
}

/// Curated subset of official EN 10219 / EN 10365 / EN 10058 / EN 10060, AISC / ASTM, GOST 30245,
/// and JIS G 3192 structural steel profiles with verified designations, wall thicknesses, and kg/m.
const STANDARD_PROFILES: &[StandardProfile] = &[
    // EN 10219 — Square Hollow Sections (SHS)
    StandardProfile { name: "SHS 25x25x2", standard: "EN 10219", family: "SHS", h_mm: 25.0, b_mm: 25.0, thickness_label: "2.0", kg_per_m: 1.40 },
    StandardProfile { name: "SHS 40x40x3", standard: "EN 10219", family: "SHS", h_mm: 40.0, b_mm: 40.0, thickness_label: "3.0", kg_per_m: 3.41 },
    StandardProfile { name: "SHS 40x40x4", standard: "EN 10219", family: "SHS", h_mm: 40.0, b_mm: 40.0, thickness_label: "4.0", kg_per_m: 4.39 },
    StandardProfile { name: "SHS 50x50x3", standard: "EN 10219", family: "SHS", h_mm: 50.0, b_mm: 50.0, thickness_label: "3.0", kg_per_m: 4.35 },
    StandardProfile { name: "SHS 50x50x4", standard: "EN 10219", family: "SHS", h_mm: 50.0, b_mm: 50.0, thickness_label: "4.0", kg_per_m: 5.64 },
    StandardProfile { name: "SHS 50x50x5", standard: "EN 10219", family: "SHS", h_mm: 50.0, b_mm: 50.0, thickness_label: "5.0", kg_per_m: 6.85 },
    StandardProfile { name: "SHS 60x60x3", standard: "EN 10219", family: "SHS", h_mm: 60.0, b_mm: 60.0, thickness_label: "3.0", kg_per_m: 5.29 },
    StandardProfile { name: "SHS 80x80x4", standard: "EN 10219", family: "SHS", h_mm: 80.0, b_mm: 80.0, thickness_label: "4.0", kg_per_m: 9.41 },
    StandardProfile { name: "SHS 100x100x4", standard: "EN 10219", family: "SHS", h_mm: 100.0, b_mm: 100.0, thickness_label: "4.0", kg_per_m: 11.9 },
    StandardProfile { name: "SHS 100x100x5", standard: "EN 10219", family: "SHS", h_mm: 100.0, b_mm: 100.0, thickness_label: "5.0", kg_per_m: 14.7 },
    StandardProfile {
        name: "SHS 100x100x6.3",
        standard: "EN 10219",
        family: "SHS",
        h_mm: 100.0,
        b_mm: 100.0,
        thickness_label: "6.3",
        kg_per_m: 18.2,
    },
    StandardProfile { name: "SHS 120x120x5", standard: "EN 10219", family: "SHS", h_mm: 120.0, b_mm: 120.0, thickness_label: "5.0", kg_per_m: 17.8 },
    StandardProfile {
        name: "SHS 150x150x6.3",
        standard: "EN 10219",
        family: "SHS",
        h_mm: 150.0,
        b_mm: 150.0,
        thickness_label: "6.3",
        kg_per_m: 28.1,
    },
    StandardProfile { name: "SHS 150x150x8", standard: "EN 10219", family: "SHS", h_mm: 150.0, b_mm: 150.0, thickness_label: "8.0", kg_per_m: 35.1 },
    StandardProfile { name: "SHS 250x250x8", standard: "EN 10219", family: "SHS", h_mm: 250.0, b_mm: 250.0, thickness_label: "8.0", kg_per_m: 60.3 },
    StandardProfile {
        name: "SHS 250x250x10",
        standard: "EN 10219",
        family: "SHS",
        h_mm: 250.0,
        b_mm: 250.0,
        thickness_label: "10.0",
        kg_per_m: 74.5,
    },
    // EN 10219 — Rectangular Hollow Sections (RHS)
    StandardProfile { name: "RHS 50x30x2", standard: "EN 10219", family: "RHS", h_mm: 50.0, b_mm: 30.0, thickness_label: "2.0", kg_per_m: 2.31 },
    StandardProfile { name: "RHS 50x30x3", standard: "EN 10219", family: "RHS", h_mm: 50.0, b_mm: 30.0, thickness_label: "3.0", kg_per_m: 3.30 },
    StandardProfile { name: "RHS 60x40x3", standard: "EN 10219", family: "RHS", h_mm: 60.0, b_mm: 40.0, thickness_label: "3.0", kg_per_m: 4.35 },
    StandardProfile { name: "RHS 80x40x3", standard: "EN 10219", family: "RHS", h_mm: 80.0, b_mm: 40.0, thickness_label: "3.0", kg_per_m: 5.29 },
    StandardProfile { name: "RHS 100x50x4", standard: "EN 10219", family: "RHS", h_mm: 100.0, b_mm: 50.0, thickness_label: "4.0", kg_per_m: 8.59 },
    StandardProfile {
        name: "RHS 200x100x6.3",
        standard: "EN 10219",
        family: "RHS",
        h_mm: 200.0,
        b_mm: 100.0,
        thickness_label: "6.3",
        kg_per_m: 27.4,
    },
    StandardProfile { name: "RHS 200x100x8", standard: "EN 10219", family: "RHS", h_mm: 200.0, b_mm: 100.0, thickness_label: "8.0", kg_per_m: 33.9 },
    StandardProfile {
        name: "RHS 250x150x6.3",
        standard: "EN 10219",
        family: "RHS",
        h_mm: 250.0,
        b_mm: 150.0,
        thickness_label: "6.3",
        kg_per_m: 37.2,
    },
    // EN 10219 — Circular Hollow Sections (CHS)
    StandardProfile { name: "CHS 48.3x3.2", standard: "EN 10219", family: "CHS", h_mm: 48.3, b_mm: 48.3, thickness_label: "3.2", kg_per_m: 3.56 },
    StandardProfile { name: "CHS 60.3x3.2", standard: "EN 10219", family: "CHS", h_mm: 60.3, b_mm: 60.3, thickness_label: "3.2", kg_per_m: 4.51 },
    StandardProfile { name: "CHS 76.1x3.2", standard: "EN 10219", family: "CHS", h_mm: 76.1, b_mm: 76.1, thickness_label: "3.2", kg_per_m: 5.80 },
    StandardProfile { name: "CHS 88.9x3.2", standard: "EN 10219", family: "CHS", h_mm: 88.9, b_mm: 88.9, thickness_label: "3.2", kg_per_m: 6.80 },
    StandardProfile { name: "CHS 114.3x4", standard: "EN 10219", family: "CHS", h_mm: 114.3, b_mm: 114.3, thickness_label: "4.0", kg_per_m: 10.9 },
    StandardProfile { name: "CHS 139.7x5", standard: "EN 10219", family: "CHS", h_mm: 139.7, b_mm: 139.7, thickness_label: "5.0", kg_per_m: 16.6 },
    StandardProfile { name: "CHS 168.3x5", standard: "EN 10219", family: "CHS", h_mm: 168.3, b_mm: 168.3, thickness_label: "5.0", kg_per_m: 20.1 },
    // EN 10365 — IPE Narrow Parallel-Flange I-Beams
    StandardProfile { name: "IPE 100", standard: "EN 10365", family: "IPE", h_mm: 100.0, b_mm: 55.0, thickness_label: "4.1/5.7", kg_per_m: 8.1 },
    StandardProfile { name: "IPE 120", standard: "EN 10365", family: "IPE", h_mm: 120.0, b_mm: 64.0, thickness_label: "4.4/6.3", kg_per_m: 10.4 },
    StandardProfile { name: "IPE 160", standard: "EN 10365", family: "IPE", h_mm: 160.0, b_mm: 82.0, thickness_label: "5.0/7.4", kg_per_m: 15.8 },
    StandardProfile { name: "IPE 180", standard: "EN 10365", family: "IPE", h_mm: 180.0, b_mm: 91.0, thickness_label: "5.3/8.0", kg_per_m: 18.8 },
    StandardProfile { name: "IPE 200", standard: "EN 10365", family: "IPE", h_mm: 200.0, b_mm: 100.0, thickness_label: "5.6/8.5", kg_per_m: 22.4 },
    StandardProfile { name: "IPE 240", standard: "EN 10365", family: "IPE", h_mm: 240.0, b_mm: 120.0, thickness_label: "6.2/9.8", kg_per_m: 30.7 },
    StandardProfile { name: "IPE 300", standard: "EN 10365", family: "IPE", h_mm: 300.0, b_mm: 150.0, thickness_label: "7.1/10.7", kg_per_m: 42.2 },
    StandardProfile { name: "IPE 360", standard: "EN 10365", family: "IPE", h_mm: 360.0, b_mm: 170.0, thickness_label: "8.0/12.7", kg_per_m: 57.1 },
    StandardProfile { name: "IPE 400", standard: "EN 10365", family: "IPE", h_mm: 400.0, b_mm: 180.0, thickness_label: "8.6/13.5", kg_per_m: 66.3 },
    // EN 10365 — PFC Parallel Flange Channels
    StandardProfile { name: "PFC 200x90", standard: "EN 10365", family: "PFC", h_mm: 200.0, b_mm: 90.0, thickness_label: "7.0/14.0", kg_per_m: 29.7 },
    StandardProfile { name: "PFC 260x90", standard: "EN 10365", family: "PFC", h_mm: 260.0, b_mm: 90.0, thickness_label: "8.0/14.0", kg_per_m: 34.8 },
    // EN 10365 — HEA Light Wide-Flange H-Beams
    StandardProfile { name: "HEA 100", standard: "EN 10365", family: "HEA", h_mm: 100.0, b_mm: 96.0, thickness_label: "5.0/8.0", kg_per_m: 16.7 },
    StandardProfile { name: "HEA 120", standard: "EN 10365", family: "HEA", h_mm: 120.0, b_mm: 114.0, thickness_label: "5.0/8.0", kg_per_m: 19.9 },
    StandardProfile { name: "HEA 160", standard: "EN 10365", family: "HEA", h_mm: 160.0, b_mm: 152.0, thickness_label: "6.0/9.0", kg_per_m: 30.4 },
    StandardProfile { name: "HEA 180", standard: "EN 10365", family: "HEA", h_mm: 180.0, b_mm: 171.0, thickness_label: "6.0/9.5", kg_per_m: 35.5 },
    StandardProfile { name: "HEA 200", standard: "EN 10365", family: "HEA", h_mm: 200.0, b_mm: 190.0, thickness_label: "6.5/10.0", kg_per_m: 42.3 },
    StandardProfile { name: "HEA 240", standard: "EN 10365", family: "HEA", h_mm: 240.0, b_mm: 230.0, thickness_label: "7.5/12.0", kg_per_m: 60.3 },
    StandardProfile { name: "HEA 300", standard: "EN 10365", family: "HEA", h_mm: 300.0, b_mm: 290.0, thickness_label: "8.5/14.0", kg_per_m: 88.3 },
    StandardProfile { name: "HEA 360", standard: "EN 10365", family: "HEA", h_mm: 350.0, b_mm: 300.0, thickness_label: "10.0/17.5", kg_per_m: 112.0 },
    // EN 10365 — HEB Standard Wide-Flange H-Beams
    StandardProfile { name: "HEB 100", standard: "EN 10365", family: "HEB", h_mm: 100.0, b_mm: 100.0, thickness_label: "6.0/10.0", kg_per_m: 20.4 },
    StandardProfile { name: "HEB 120", standard: "EN 10365", family: "HEB", h_mm: 120.0, b_mm: 120.0, thickness_label: "6.5/11.0", kg_per_m: 26.7 },
    StandardProfile { name: "HEB 160", standard: "EN 10365", family: "HEB", h_mm: 160.0, b_mm: 160.0, thickness_label: "8.0/13.0", kg_per_m: 42.6 },
    StandardProfile { name: "HEB 180", standard: "EN 10365", family: "HEB", h_mm: 180.0, b_mm: 180.0, thickness_label: "8.5/14.0", kg_per_m: 51.2 },
    StandardProfile { name: "HEB 200", standard: "EN 10365", family: "HEB", h_mm: 200.0, b_mm: 200.0, thickness_label: "9.0/15.0", kg_per_m: 61.3 },
    StandardProfile { name: "HEB 240", standard: "EN 10365", family: "HEB", h_mm: 240.0, b_mm: 240.0, thickness_label: "10.0/17.0", kg_per_m: 83.2 },
    StandardProfile { name: "HEB 300", standard: "EN 10365", family: "HEB", h_mm: 300.0, b_mm: 300.0, thickness_label: "11.0/19.0", kg_per_m: 117.0 },
    StandardProfile { name: "HEB 360", standard: "EN 10365", family: "HEB", h_mm: 360.0, b_mm: 300.0, thickness_label: "12.5/22.5", kg_per_m: 142.0 },
    // EN 10058 — Hot-Rolled Flat Bars (FB)
    StandardProfile { name: "FB 30x5", standard: "EN 10058", family: "FB", h_mm: 30.0, b_mm: 5.0, thickness_label: "5.0", kg_per_m: 1.18 },
    StandardProfile { name: "FB 40x5", standard: "EN 10058", family: "FB", h_mm: 40.0, b_mm: 5.0, thickness_label: "5.0", kg_per_m: 1.57 },
    StandardProfile { name: "FB 40x8", standard: "EN 10058", family: "FB", h_mm: 40.0, b_mm: 8.0, thickness_label: "8.0", kg_per_m: 2.51 },
    StandardProfile { name: "FB 50x6", standard: "EN 10058", family: "FB", h_mm: 50.0, b_mm: 6.0, thickness_label: "6.0", kg_per_m: 2.36 },
    StandardProfile { name: "FB 50x10", standard: "EN 10058", family: "FB", h_mm: 50.0, b_mm: 10.0, thickness_label: "10.0", kg_per_m: 3.93 },
    StandardProfile { name: "FB 60x10", standard: "EN 10058", family: "FB", h_mm: 60.0, b_mm: 10.0, thickness_label: "10.0", kg_per_m: 4.71 },
    StandardProfile { name: "FB 80x10", standard: "EN 10058", family: "FB", h_mm: 80.0, b_mm: 10.0, thickness_label: "10.0", kg_per_m: 6.28 },
    StandardProfile { name: "FB 80x16", standard: "EN 10058", family: "FB", h_mm: 80.0, b_mm: 16.0, thickness_label: "16.0", kg_per_m: 10.05 },
    StandardProfile { name: "FB 100x10", standard: "EN 10058", family: "FB", h_mm: 100.0, b_mm: 10.0, thickness_label: "10.0", kg_per_m: 7.85 },
    StandardProfile { name: "FB 100x12", standard: "EN 10058", family: "FB", h_mm: 100.0, b_mm: 12.0, thickness_label: "12.0", kg_per_m: 9.42 },
    StandardProfile { name: "FB 100x15", standard: "EN 10058", family: "FB", h_mm: 100.0, b_mm: 15.0, thickness_label: "15.0", kg_per_m: 11.78 },
    StandardProfile { name: "FB 120x10", standard: "EN 10058", family: "FB", h_mm: 120.0, b_mm: 10.0, thickness_label: "10.0", kg_per_m: 9.42 },
    StandardProfile { name: "FB 150x12", standard: "EN 10058", family: "FB", h_mm: 150.0, b_mm: 12.0, thickness_label: "12.0", kg_per_m: 14.13 },
    StandardProfile { name: "FB 150x15", standard: "EN 10058", family: "FB", h_mm: 150.0, b_mm: 15.0, thickness_label: "15.0", kg_per_m: 17.66 },
    // EN 10060 — Hot-Rolled Round Bars / Shafts (Ø)
    StandardProfile { name: "Ø12", standard: "EN 10060", family: "RB", h_mm: 12.0, b_mm: 12.0, thickness_label: "Solid", kg_per_m: 0.888 },
    StandardProfile { name: "Ø16", standard: "EN 10060", family: "RB", h_mm: 16.0, b_mm: 16.0, thickness_label: "Solid", kg_per_m: 1.58 },
    StandardProfile { name: "Ø20", standard: "EN 10060", family: "RB", h_mm: 20.0, b_mm: 20.0, thickness_label: "Solid", kg_per_m: 2.47 },
    StandardProfile { name: "Ø25", standard: "EN 10060", family: "RB", h_mm: 25.0, b_mm: 25.0, thickness_label: "Solid", kg_per_m: 3.85 },
    StandardProfile { name: "Ø30", standard: "EN 10060", family: "RB", h_mm: 30.0, b_mm: 30.0, thickness_label: "Solid", kg_per_m: 5.55 },
    StandardProfile { name: "Ø40", standard: "EN 10060", family: "RB", h_mm: 40.0, b_mm: 40.0, thickness_label: "Solid", kg_per_m: 9.86 },
    StandardProfile { name: "Ø50", standard: "EN 10060", family: "RB", h_mm: 50.0, b_mm: 50.0, thickness_label: "Solid", kg_per_m: 15.41 },
    StandardProfile { name: "Ø60", standard: "EN 10060", family: "RB", h_mm: 60.0, b_mm: 60.0, thickness_label: "Solid", kg_per_m: 22.19 },
    StandardProfile { name: "Ø80", standard: "EN 10060", family: "RB", h_mm: 80.0, b_mm: 80.0, thickness_label: "Solid", kg_per_m: 39.46 },
    StandardProfile { name: "Ø100", standard: "EN 10060", family: "RB", h_mm: 100.0, b_mm: 100.0, thickness_label: "Solid", kg_per_m: 61.65 },
    // AISC / ASTM (US Imperial → metric mm equivalents)
    StandardProfile { name: "W8x18", standard: "AISC", family: "IPE", h_mm: 207.0, b_mm: 133.0, thickness_label: "5.84/8.38", kg_per_m: 26.6 },
    StandardProfile { name: "W10x22", standard: "AISC", family: "IPE", h_mm: 259.0, b_mm: 146.0, thickness_label: "6.10/9.14", kg_per_m: 32.7 },
    StandardProfile { name: "W12x26", standard: "AISC", family: "IPE", h_mm: 310.0, b_mm: 165.0, thickness_label: "5.84/9.65", kg_per_m: 38.7 },
    StandardProfile { name: "W14x30", standard: "AISC", family: "IPE", h_mm: 351.0, b_mm: 171.0, thickness_label: "6.86/9.78", kg_per_m: 44.6 },
    StandardProfile { name: "HSS 4x4x1/4", standard: "ASTM A500", family: "SHS", h_mm: 102.0, b_mm: 102.0, thickness_label: "6.35", kg_per_m: 18.1 },
    StandardProfile { name: "HSS 6x4x1/4", standard: "ASTM A500", family: "RHS", h_mm: 152.0, b_mm: 102.0, thickness_label: "6.35", kg_per_m: 23.2 },
    // GOST 30245 (Russian/CIS cold-formed hollow sections)
    StandardProfile {
        name: "SHS 100x100x4",
        standard: "GOST 30245",
        family: "SHS",
        h_mm: 100.0,
        b_mm: 100.0,
        thickness_label: "4.0",
        kg_per_m: 11.73,
    },
    StandardProfile {
        name: "SHS 120x120x5",
        standard: "GOST 30245",
        family: "SHS",
        h_mm: 120.0,
        b_mm: 120.0,
        thickness_label: "5.0",
        kg_per_m: 17.55,
    },
    // JIS G 3192 (Japanese H-Beams)
    StandardProfile {
        name: "H 100x100",
        standard: "JIS G 3192",
        family: "HEA",
        h_mm: 100.0,
        b_mm: 100.0,
        thickness_label: "6.0/8.0",
        kg_per_m: 16.9,
    },
    StandardProfile {
        name: "H 150x150",
        standard: "JIS G 3192",
        family: "HEA",
        h_mm: 150.0,
        b_mm: 150.0,
        thickness_label: "7.0/10.0",
        kg_per_m: 31.1,
    },
    StandardProfile {
        name: "H 200x100",
        standard: "JIS G 3192",
        family: "IPE",
        h_mm: 200.0,
        b_mm: 100.0,
        thickness_label: "5.5/8.0",
        kg_per_m: 20.9,
    },
    StandardProfile {
        name: "H 200x200",
        standard: "JIS G 3192",
        family: "HEB",
        h_mm: 200.0,
        b_mm: 200.0,
        thickness_label: "8.0/12.0",
        kg_per_m: 49.9,
    },
    StandardProfile {
        name: "H 300x150",
        standard: "JIS G 3192",
        family: "IPE",
        h_mm: 300.0,
        b_mm: 150.0,
        thickness_label: "6.5/9.0",
        kg_per_m: 36.7,
    },
];

/// Matches outer dimensions `(mid, thin)` and optional family hints in `body_name` to the closest
/// official standard profile designation inside the selected library (`0` = All).
fn match_standard_profile(body_name: &str, mid: f64, thin: f64, library_idx: usize) -> Option<&'static StandardProfile> {
    let up = body_name.to_ascii_uppercase();
    let want_family = if up.contains("CHS") || up.contains("PIPE") {
        Some("CHS")
    } else if up.contains("SHAFT") || up.contains("MIL") || up.contains("ROUND") || up.contains("ROD") || up.contains("RB") {
        Some("RB")
    } else if up.contains("FB") || up.contains("FLAT") || up.contains("LAMA") || up.contains("BAR") {
        Some("FB")
    } else if up.contains("SHS") || up.contains("10219") {
        Some("SHS")
    } else if up.contains("RHS") {
        Some("RHS")
    } else if up.contains("HEA") {
        Some("HEA")
    } else if up.contains("HEB") {
        Some("HEB")
    } else if up.contains("PFC") || up.contains("UPN") || up.contains("CHANNEL") {
        Some("PFC")
    } else if up.contains("IPE") || up.contains("IB") || up.contains("BEAM") || up.contains("GIRDER") {
        Some("IPE")
    } else {
        None
    };

    let mut best: Option<(&'static StandardProfile, f64)> = None;
    for sp in STANDARD_PROFILES {
        if !profile_in_library(sp, library_idx) {
            continue;
        }
        if let Some(f) = want_family {
            if sp.family != f && !(f == "IPE" && (sp.family == "HEA" || sp.family == "HEB")) {
                continue;
            }
        }
        let dh = (sp.h_mm - mid).abs();
        let db = (sp.b_mm - thin).abs();
        let err = dh + db;
        // Require close outer-dimension match (<= 14 mm combined error or <= 6%).
        let tol = (mid * 0.06).max(6.0);
        if dh <= tol && db <= tol && best.is_none_or(|(_, be)| err < be) {
            best = Some((sp, err));
        }
    }
    best.map(|(sp, _)| sp)
}

/// One editable cut piece row in the 1D Profile Nesting window.
#[derive(Clone, Debug)]
pub struct PieceRow {
    pub id: String,
    pub profile: String,
    pub wall_thickness: String,
    pub length_mm: f64,
    pub quantity: usize,
    pub angle_left_deg: f64,
    pub angle_right_deg: f64,
    pub reversible: bool,
    pub weight_kg_per_m: f64,
}

/// Persistent UI state for the standalone 1D Profile Nesting window.
pub struct Nest1DPanel {
    pub open: bool,
    pub use_inches: bool,
    pub kerf_mm: f64,
    pub remnant_min_mm: f64,
    pub miter_nesting: bool,
    pub profile_width_mm: f64,
    pub set_multiplier: usize,
    pub prefer_remnants: bool,
    pub allow_full_bar_use: bool,
    /// Selected standard library index (`0 = All`, `1 = EN/DIN`, `2 = AISC/ASTM`, `3 = GOST`, `4 = JIS`).
    pub standard_library_idx: usize,
    pub stock_bars: Vec<StockBarRow>,
    pub custom_stock_len_mm: f64,
    pub custom_stock_qty: usize,
    pub pieces: Vec<PieceRow>,
    pub input_table_h: f32,
    /// User-resizable column widths for `CUT PIECES` (`ID, Profile, t, Len, Qty, ∠L, ∠R, kg/m`).
    pub piece_col_widths: [f32; 8],
    // Cost estimation
    pub currency_idx: usize,
    pub cost_per_cut: f64,
    pub labor_rate_per_hour: f64,
    pub sec_per_cut: f64,
    pub fallback_price_per_kg: f64,
    // Results & view state
    pub last_result: Option<Nest1DResult>,
    pub active_group: usize,
    pub selected_piece: Option<usize>,
    pub show_all_bars: bool,
    pub status: Option<String>,
    pub error: Option<String>,
}

impl Default for Nest1DPanel {
    fn default() -> Self {
        Self {
            open: true,
            use_inches: false,
            kerf_mm: 3.0,
            remnant_min_mm: 500.0,
            miter_nesting: false,
            profile_width_mm: 40.0,
            set_multiplier: 1,
            prefer_remnants: true,
            allow_full_bar_use: true,
            standard_library_idx: 0,
            stock_bars: vec![
                StockBarRow {
                    enabled: true,
                    id: "6000 mm".into(),
                    length_mm: 6000.0,
                    trim_left_mm: 10.0,
                    trim_right_mm: 10.0,
                    quantity: 0,
                    cost_per_bar: 0.0,
                    is_remnant: false,
                },
                StockBarRow {
                    enabled: false,
                    id: "12000 mm".into(),
                    length_mm: 12000.0,
                    trim_left_mm: 10.0,
                    trim_right_mm: 10.0,
                    quantity: 0,
                    cost_per_bar: 0.0,
                    is_remnant: false,
                },
            ],
            custom_stock_len_mm: 9000.0,
            custom_stock_qty: 0,
            pieces: vec![
                PieceRow {
                    id: "P1".into(),
                    profile: "SHS 40x40x3".into(),
                    wall_thickness: "3.0".into(),
                    length_mm: 2450.0,
                    quantity: 4,
                    angle_left_deg: 90.0,
                    angle_right_deg: 90.0,
                    reversible: true,
                    weight_kg_per_m: 3.41,
                },
                PieceRow {
                    id: "P2".into(),
                    profile: "RHS 50x30x2".into(),
                    wall_thickness: "2.0".into(),
                    length_mm: 1180.0,
                    quantity: 4,
                    angle_left_deg: 45.0,
                    angle_right_deg: 45.0,
                    reversible: true,
                    weight_kg_per_m: 2.31,
                },
            ],
            input_table_h: 220.0,
            piece_col_widths: [128.0, 214.0, 62.0, 62.0, 42.0, 42.0, 42.0, 50.0],
            currency_idx: 0,
            cost_per_cut: 0.25,
            labor_rate_per_hour: 25.0,
            sec_per_cut: 20.0,
            fallback_price_per_kg: 1.5,
            last_result: None,
            active_group: 0,
            selected_piece: Some(0),
            show_all_bars: false,
            status: None,
            error: None,
        }
    }
}

fn unit_scale(use_inches: bool) -> f64 {
    if use_inches { 25.4 } else { 1.0 }
}

fn unit_label(use_inches: bool) -> &'static str {
    if use_inches { "in" } else { "mm" }
}

fn piece_color(id: &str) -> Color32 {
    const PALETTE: [Color32; 8] = [
        Color32::from_rgb(56, 130, 206),
        Color32::from_rgb(46, 160, 120),
        Color32::from_rgb(218, 138, 42),
        Color32::from_rgb(138, 92, 198),
        Color32::from_rgb(52, 168, 184),
        Color32::from_rgb(198, 94, 118),
        Color32::from_rgb(112, 162, 68),
        Color32::from_rgb(88, 108, 204),
    ];
    let hash = id.bytes().fold(0usize, |acc, b| acc.wrapping_mul(31).wrapping_add(usize::from(b)));
    PALETTE[hash % PALETTE.len()]
}

fn compute_total_cost(panel: &Nest1DPanel, res: &Nest1DResult) -> (f64, f64, f64) {
    let mat_cost = if res.total_material_cost > 1e-6 { res.total_material_cost } else { res.total_weight_kg * panel.fallback_price_per_kg.max(0.0) };
    let saw_cost = (res.total_saw_cuts as f64) * panel.cost_per_cut.max(0.0);
    let labor_hours = (res.total_saw_cuts as f64) * panel.sec_per_cut.max(0.0) / 3600.0;
    let labor_cost = labor_hours * panel.labor_rate_per_hour.max(0.0);
    (mat_cost, saw_cost + labor_cost, mat_cost + saw_cost + labor_cost)
}

fn run_nest(panel: &mut Nest1DPanel) {
    panel.error = None;
    panel.status = None;
    let stocks: Vec<BarStockSpec> = panel
        .stock_bars
        .iter()
        .filter(|s| s.enabled && s.length_mm > 0.0)
        .map(|s| BarStockSpec {
            id: if s.id.trim().is_empty() { format!("{:.0} mm", s.length_mm) } else { s.id.trim().to_string() },
            length_mm: s.length_mm,
            trim_left_mm: s.trim_left_mm.max(0.0),
            trim_right_mm: s.trim_right_mm.max(0.0),
            quantity: s.quantity,
            cost_per_bar: s.cost_per_bar.max(0.0),
            is_remnant: s.is_remnant,
        })
        .collect();
    if stocks.is_empty() {
        panel.error = Some("Enable at least one stock bar length.".to_string());
        return;
    }
    let pieces: Vec<CutPiece> = panel
        .pieces
        .iter()
        .filter(|p| p.quantity > 0 && p.length_mm > 0.0)
        .map(|p| CutPiece {
            id: if p.id.trim().is_empty() { "Piece".to_string() } else { p.id.trim().to_string() },
            profile: if p.profile.trim().is_empty() { "Default Profile".to_string() } else { p.profile.trim().to_string() },
            length_mm: p.length_mm,
            quantity: p.quantity,
            angle_left_deg: p.angle_left_deg,
            angle_right_deg: p.angle_right_deg,
            reversible: p.reversible,
            weight_kg_per_m: p.weight_kg_per_m.max(0.0),
        })
        .collect();
    if pieces.is_empty() {
        panel.error = Some("Add at least one cut piece with quantity > 0.".to_string());
        return;
    }
    let opts = Nest1DOptions {
        kerf_mm: panel.kerf_mm.max(0.0),
        remnant_min_mm: panel.remnant_min_mm.max(0.0),
        miter_nesting: panel.miter_nesting,
        profile_width_mm: panel.profile_width_mm.max(0.0),
        set_multiplier: panel.set_multiplier.max(1),
        prefer_remnants: panel.prefer_remnants,
        allow_full_bar_use: panel.allow_full_bar_use,
    };
    match nest_profiles_1d(&pieces, &stocks, &opts) {
        Ok(res) => {
            panel.active_group = 0;
            panel.status = Some(format!(
                "Done: {} bars across {} profile(s), {:.1}% utilization, {} saw cuts, {} unplaced.",
                res.total_bars,
                res.groups.len(),
                res.total_utilization_pct,
                res.total_saw_cuts,
                res.unplaced_count
            ));
            panel.last_result = Some(res);
        }
        Err(e) => {
            panel.error = Some(e.to_string());
        }
    }
}

fn pull_frame_members(app: &SolveApp, panel: &mut Nest1DPanel) {
    let state = app.session.model.state();
    let mut added = 0usize;
    for body in &state.bodies {
        let Some(feat) = app.session.doc.feature(body.feature) else { continue };
        let FeatureKind::FrameMember { .. } = feat.kind else { continue };
        let bbox = body.mesh_bounds();
        let size = bbox.size();
        let length_mm = size.x.max(size.y).max(size.z);
        if !length_mm.is_finite() || length_mm < 1.0 {
            continue;
        }
        let profile_name = feat.name.clone();
        if let Some(existing) = panel.pieces.iter_mut().find(|p| p.profile == profile_name && (p.length_mm - length_mm).abs() < 0.5) {
            existing.quantity += 1;
        } else {
            panel.pieces.push(PieceRow {
                id: body.name.clone(),
                profile: profile_name,
                wall_thickness: "—".into(),
                length_mm: (length_mm * 10.0).round() / 10.0,
                quantity: 1,
                angle_left_deg: 90.0,
                angle_right_deg: 90.0,
                reversible: true,
                weight_kg_per_m: 0.0,
            });
        }
        added += 1;
    }
    if added == 0 {
        panel.status = Some("No native FrameMember features found. For STEP assemblies, click \"Detect Profiles (STEP)\".".to_string());
    } else {
        panel.status = Some(format!("Pulled {added} frame member(s) from the open design."));
    }
}

/// Scans all solid bodies in an open STEP/imported assembly and classifies slender structural
/// profiles (tubes, box sections, beams, bars) while skipping flat plates and enclosure panels.
fn detect_step_profiles(app: &SolveApp, panel: &mut Nest1DPanel) {
    let state = app.session.model.state();
    let sheet_names: std::collections::BTreeSet<&str> = state.surface_sheets.iter().map(|s| s.body.as_str()).collect();

    let mut found_bodies = 0usize;
    let mut skipped_sheets = 0usize;
    let mut skipped_other = 0usize;

    for body in &state.bodies {
        if sheet_names.contains(body.name.as_str()) {
            skipped_sheets += 1;
            continue;
        }
        let bbox = body.mesh_bounds();
        let size = bbox.size();
        let mut dims = [size.x.abs(), size.y.abs(), size.z.abs()];
        if dims.iter().any(|d| !d.is_finite() || *d <= 0.1) {
            continue;
        }
        dims.sort_by(f64::total_cmp);
        let (thin, mid, long) = (dims[0], dims[1], dims[2]);

        // Structural profile heuristic:
        // - long axis is at least 3x the wider cross-section dimension
        // - cross-section fits realistic structural profiles (6..=400 mm)
        // - rejects very thin flat strips/panels (thin / mid < 0.25 when thin < 12 mm)
        let is_long = long >= mid * 3.0 && long >= 80.0;
        let is_profile_section = mid >= 6.0 && mid <= 400.0 && (thin >= 5.0 || thin / mid >= 0.10);

        if !(is_long && is_profile_section) {
            if thin <= 12.0 && mid >= 30.0 {
                skipped_sheets += 1;
            } else {
                skipped_other += 1;
            }
            continue;
        }

        let (profile, wall_thickness, kg_per_m) = if let Some(sp) = match_standard_profile(&body.name, mid, thin, panel.standard_library_idx) {
            (format!("{} ({})", sp.name, sp.standard), sp.thickness_label.to_string(), sp.kg_per_m)
        } else {
            let sec_a = mid.round();
            let sec_b = thin.round();
            (format!("~{sec_a:.0}x{sec_b:.0}"), "—".to_string(), 0.0)
        };
        let length_mm = (long * 10.0).round() / 10.0;

        if let Some(existing) = panel.pieces.iter_mut().find(|p| p.profile == profile && (p.length_mm - length_mm).abs() < 1.0) {
            existing.quantity += 1;
        } else {
            let short_id = if body.name.chars().count() > 18 { body.name.chars().take(18).collect::<String>() } else { body.name.clone() };
            panel.pieces.push(PieceRow {
                id: short_id,
                profile,
                wall_thickness,
                length_mm,
                quantity: 1,
                angle_left_deg: 90.0,
                angle_right_deg: 90.0,
                reversible: true,
                weight_kg_per_m: kg_per_m,
            });
        }
        found_bodies += 1;
    }

    if found_bodies == 0 {
        panel.status = Some(format!("No STEP profiles detected (skipped {skipped_sheets} sheet/plate body(s), {skipped_other} other)."));
    } else {
        panel.status = Some(format!(
            "Detected {found_bodies} profile body(s) from STEP (skipped {skipped_sheets} plate/panel, {skipped_other} other). Check lengths/angles before running."
        ));
    }
}

fn parse_csv_pieces(text: &str) -> Vec<PieceRow> {
    let mut out = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let sep = if line.contains(';') { ';' } else { ',' };
        let cols: Vec<&str> = line.split(sep).map(|s| s.trim().trim_matches('"')).collect();
        if cols.len() < 3 {
            continue;
        }
        // Skip header row if length column is not numeric.
        let Ok(length_mm) = cols[2].replace(',', ".").parse::<f64>() else {
            continue;
        };
        if !length_mm.is_finite() || length_mm <= 0.0 {
            continue;
        }
        let id = if cols[0].is_empty() { format!("P{}", idx + 1) } else { cols[0].to_string() };
        let profile = if cols[1].is_empty() { "Default Profile".to_string() } else { cols[1].to_string() };
        let quantity = cols.get(3).and_then(|s| s.parse::<usize>().ok()).unwrap_or(1).max(1);
        let angle_left_deg = cols.get(4).and_then(|s| s.replace(',', ".").parse::<f64>().ok()).unwrap_or(90.0);
        let angle_right_deg = cols.get(5).and_then(|s| s.replace(',', ".").parse::<f64>().ok()).unwrap_or(90.0);
        let weight_kg_per_m = cols.get(6).and_then(|s| s.replace(',', ".").parse::<f64>().ok()).unwrap_or(0.0);
        out.push(PieceRow {
            id,
            profile,
            wall_thickness: "—".into(),
            length_mm,
            quantity,
            angle_left_deg,
            angle_right_deg,
            reversible: true,
            weight_kg_per_m,
        });
    }
    out
}

fn export_csv(panel: &Nest1DPanel, res: &Nest1DResult) -> Result<String, String> {
    let mut csv = String::from(
        "profile,bar_index,stock_id,stock_length_mm,is_remnant,pattern,cut_index,piece_id,start_mm,length_mm,angle_left_deg,angle_right_deg,bar_waste_mm,reusable_remnant\n",
    );
    for g in &res.groups {
        for (bi, bar) in g.bars.iter().enumerate() {
            let pat =
                g.patterns.iter().find(|pt| pt.stock_id == bar.stock_id && pt.sample_bar.cuts.len() == bar.cuts.len()).map_or(0, |pt| pt.pattern_id);
            for (ci, cut) in bar.cuts.iter().enumerate() {
                let _ = writeln!(
                    csv,
                    "\"{}\",{},\"{}\",{:.2},{},P{},{},\"{}\",{:.2},{:.2},{:.1},{:.1},{:.2},{}",
                    g.profile.replace('"', "\"\""),
                    bi + 1,
                    bar.stock_id.replace('"', "\"\""),
                    bar.stock_length_mm,
                    bar.is_remnant,
                    pat,
                    ci + 1,
                    cut.piece_id.replace('"', "\"\""),
                    cut.start_mm,
                    cut.length_mm,
                    cut.angle_left_deg,
                    cut.angle_right_deg,
                    bar.waste_mm,
                    bar.is_reusable_remnant
                );
            }
        }
    }
    let _ = panel;
    Ok(csv)
}

fn pdf_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\\' => out.push_str("\\\\"),
            ' '..='~' => out.push(c),
            _ => out.push('?'),
        }
    }
    out
}

/// One aggregated purchasing / RFQ row grouped by `(profile, stock_length_mm)`.
struct RfqRow {
    profile: String,
    stock_length_mm: f64,
    bar_count: usize,
    total_length_m: f64,
    weight_kg: f64,
    utilization_pct: f64,
}

fn build_rfq_rows(res: &Nest1DResult) -> Vec<RfqRow> {
    let mut map: std::collections::BTreeMap<(String, i64), (String, f64, usize, f64, f64)> = std::collections::BTreeMap::new();
    for g in &res.groups {
        let group_kg_per_m = if g.total_stock_mm > 1e-6 { g.total_weight_kg / (g.total_stock_mm / 1000.0) } else { 0.0 };
        for bar in &g.bars {
            let key = (g.profile.clone(), (bar.stock_length_mm * 10.0).round() as i64);
            let entry = map.entry(key).or_insert_with(|| (g.profile.clone(), bar.stock_length_mm, 0, 0.0, 0.0));
            entry.2 += 1;
            entry.3 += bar.used_mm;
            entry.4 += (bar.stock_length_mm / 1000.0) * group_kg_per_m;
        }
    }
    map.into_values()
        .map(|(profile, stock_length_mm, bar_count, used_mm, weight_kg)| {
            let total_mm = stock_length_mm * (bar_count as f64);
            let util = if total_mm > 1e-6 { (used_mm / total_mm * 100.0).clamp(0.0, 100.0) } else { 0.0 };
            RfqRow { profile, stock_length_mm, bar_count, total_length_m: total_mm / 1000.0, weight_kg, utilization_pct: util }
        })
        .collect()
}

fn build_rfq_tsv(res: &Nest1DResult, use_inches: bool) -> String {
    let sc = unit_scale(use_inches);
    let ul = unit_label(use_inches);
    let mut out = format!("Profile\tStock Len ({ul})\tQty (bars)\tTotal Len (m)\tWeight (kg)\tUtil (%)\n");
    let rows = build_rfq_rows(res);
    let mut tot_bars = 0usize;
    let mut tot_m = 0.0_f64;
    let mut tot_kg = 0.0_f64;
    for r in &rows {
        let _ = writeln!(
            out,
            "{}\t{:.0}\t{}\t{:.2}\t{:.1}\t{:.1}",
            r.profile,
            r.stock_length_mm / sc,
            r.bar_count,
            r.total_length_m,
            r.weight_kg,
            r.utilization_pct
        );
        tot_bars += r.bar_count;
        tot_m += r.total_length_m;
        tot_kg += r.weight_kg;
    }
    let _ = writeln!(out, "TOTAL\t-\t{tot_bars}\t{tot_m:.2}\t{tot_kg:.1}\t{:.1}", res.total_utilization_pct);
    out
}

/// Builds a compact zero-dependency A4 Landscape PDF 1.4 cutting list report.
fn build_pdf_report(panel: &Nest1DPanel, res: &Nest1DResult) -> Vec<u8> {
    let page_w = 842.0_f64;
    let page_h = 595.0_f64;
    let margin = 36.0_f64;
    let bar_x = margin;
    let bar_w = page_w - 2.0 * margin;
    let cur = CURRENCIES.get(panel.currency_idx).copied().unwrap_or("EUR");
    let pdf_cur = if cur == "₺" {
        "TL"
    } else if cur == "€" {
        "EUR"
    } else {
        cur
    };
    let (_, _, total_cost) = compute_total_cost(panel, res);

    let mut pages: Vec<String> = Vec::new();
    let mut stream = String::new();
    let mut y = page_h - margin;

    let flush_header = |s: &mut String, yy: &mut f64, title: &str| {
        let _ = writeln!(s, "0.1 0.14 0.22 rg BT /F1 14 Tf {margin:.1} {yy:.1} Td ({}) Tj ET", pdf_escape(title));
        *yy -= 18.0;
        let _ = writeln!(
            s,
            "0.25 0.28 0.35 rg BT /F1 9 Tf {margin:.1} {yy:.1} Td ({}) Tj ET",
            pdf_escape(&format!(
                "Bars: {}  |  Util: {:.1}%  |  Remnant: {:.2} m  |  Scrap: {:.2} m  |  Saw cuts: {}  |  Weight: {:.1} kg  |  Est. Cost: {:.2} {}",
                res.total_bars,
                res.total_utilization_pct,
                res.total_remnant_mm / 1000.0,
                res.total_scrap_mm / 1000.0,
                res.total_saw_cuts,
                res.total_weight_kg,
                total_cost,
                pdf_cur
            ))
        );
        *yy -= 14.0;
        let _ = writeln!(s, "0.75 0.78 0.84 RG 0.8 w {margin:.1} {yy:.1} m {:.1} {yy:.1} l S", page_w - margin);
        *yy -= 18.0;
    };

    flush_header(&mut stream, &mut y, "SolidCraft - 1D Profile Nesting Report");

    // Purchase / Material Summary (RFQ) table at the top of page 1 (selectable text for copy-paste).
    let rfq_rows = build_rfq_rows(res);
    if !rfq_rows.is_empty() {
        let _ = writeln!(stream, "0.12 0.28 0.56 rg BT /F1 11 Tf {margin:.1} {y:.1} Td (Material / Purchase Summary \\(RFQ\\)) Tj ET");
        y -= 15.0;
        let _ = writeln!(stream, "0.91 0.93 0.97 rg {margin:.1} {:.1} {bar_w:.1} 14.0 re f", y - 3.0);
        let col_x = [margin + 4.0, margin + 290.0, margin + 390.0, margin + 475.0, margin + 580.0, margin + 680.0];
        let hdrs = ["Profile Designation", "Stock Len (mm)", "Qty (bars)", "Total Len (m)", "Weight (kg)", "Util (%)"];
        for (cx, h) in col_x.iter().zip(hdrs.iter()) {
            let _ = writeln!(stream, "0.1 0.14 0.22 rg BT /F1 8.5 Tf {cx:.1} {y:.1} Td ({}) Tj ET", pdf_escape(h));
        }
        y -= 14.0;
        let mut tot_m = 0.0_f64;
        for r in &rfq_rows {
            if y < 60.0 {
                pages.push(std::mem::take(&mut stream));
                y = page_h - margin;
                flush_header(&mut stream, &mut y, "SolidCraft - 1D Profile Nesting Report (cont.)");
            }
            tot_m += r.total_length_m;
            let vals = [
                r.profile.clone(),
                format!("{:.0}", r.stock_length_mm),
                format!("{}", r.bar_count),
                format!("{:.2}", r.total_length_m),
                format!("{:.1}", r.weight_kg),
                format!("{:.1}%", r.utilization_pct),
            ];
            for (cx, v) in col_x.iter().zip(vals.iter()) {
                let _ = writeln!(stream, "0.18 0.20 0.25 rg BT /F1 8 Tf {cx:.1} {y:.1} Td ({}) Tj ET", pdf_escape(v));
            }
            let _ = writeln!(stream, "0.86 0.88 0.92 RG 0.4 w {margin:.1} {:.1} m {:.1} {:.1} l S", y - 3.0, page_w - margin, y - 3.0);
            y -= 13.0;
        }
        let totals = [
            "TOTAL".to_string(),
            "-".to_string(),
            format!("{}", res.total_bars),
            format!("{tot_m:.2}"),
            format!("{:.1}", res.total_weight_kg),
            format!("{:.1}%", res.total_utilization_pct),
        ];
        for (cx, v) in col_x.iter().zip(totals.iter()) {
            let _ = writeln!(stream, "0.10 0.22 0.45 rg BT /F1 8.5 Tf {cx:.1} {y:.1} Td ({}) Tj ET", pdf_escape(v));
        }
        y -= 10.0;
        let _ = writeln!(stream, "0.60 0.66 0.78 RG 0.9 w {margin:.1} {y:.1} m {:.1} {y:.1} l S", page_w - margin);
        y -= 18.0;
    }

    for g in &res.groups {
        if y < 110.0 {
            pages.push(std::mem::take(&mut stream));
            y = page_h - margin;
            flush_header(&mut stream, &mut y, "SolidCraft - 1D Profile Nesting Report (cont.)");
        }
        let _ = writeln!(
            stream,
            "0.12 0.28 0.56 rg BT /F1 11 Tf {margin:.1} {y:.1} Td ({}) Tj ET",
            pdf_escape(&format!(
                "Profile: {}  ({} bars, {:.1}% util, {:.1} kg, {} cuts)",
                g.profile,
                g.bars.len(),
                g.utilization_pct,
                g.total_weight_kg,
                g.total_saw_cuts
            ))
        );
        y -= 16.0;

        for pat in &g.patterns {
            if y < 60.0 {
                pages.push(std::mem::take(&mut stream));
                y = page_h - margin;
                flush_header(&mut stream, &mut y, "SolidCraft - 1D Profile Nesting Report (cont.)");
            }
            let bar = &pat.sample_bar;
            let rem_kind = if bar.used_as_full_bar {
                "FULL BAR - USE AS-IS, 0 CUTS"
            } else if bar.is_reusable_remnant {
                "REM"
            } else {
                "SCRAP"
            };
            let _ = writeln!(
                stream,
                "0.15 0.15 0.18 rg BT /F1 8 Tf {margin:.1} {y:.1} Td ({}) Tj ET",
                pdf_escape(&format!(
                    "P{} (x{})  {} [{:.0} mm]  ->  {}  |  leftover: {:.0} mm ({rem_kind})",
                    pat.pattern_id, pat.count, pat.stock_id, pat.stock_length_mm, pat.summary, bar.waste_mm
                ))
            );
            y -= 18.0;

            let scale = if bar.stock_length_mm > 1e-6 { bar_w / bar.stock_length_mm } else { 0.0 };
            let bh = 14.0_f64;
            let _ = writeln!(stream, "0.90 0.91 0.93 rg 0.55 0.58 0.65 RG 0.5 w {bar_x:.1} {y:.1} {bar_w:.1} {bh:.1} re B");
            for cut in &bar.cuts {
                let cx = bar_x + cut.start_mm * scale;
                let cw = (cut.length_mm * scale).max(1.0);
                let _ = writeln!(stream, "0.22 0.50 0.80 rg 0.1 0.25 0.45 RG 0.4 w {cx:.1} {y:.1} {cw:.1} {bh:.1} re B");
                if cw > 24.0 {
                    let _ = writeln!(
                        stream,
                        "1 1 1 rg BT /F1 6.5 Tf {:.1} {:.1} Td ({}) Tj ET",
                        cx + 2.0,
                        y + 4.0,
                        pdf_escape(&format!("{:.0}", cut.length_mm))
                    );
                }
            }
            if bar.waste_mm > 0.5 {
                let wx = bar_x + (bar.stock_length_mm - bar.trim_right_mm - bar.waste_mm) * scale;
                let ww = (bar.waste_mm * scale).max(0.5);
                if bar.is_reusable_remnant {
                    let _ = writeln!(stream, "0.18 0.62 0.36 rg {wx:.1} {y:.1} {ww:.1} {bh:.1} re f");
                } else {
                    let _ = writeln!(stream, "0.78 0.26 0.24 rg {wx:.1} {y:.1} {ww:.1} {bh:.1} re f");
                }
            }
            y -= 14.0;
        }
        y -= 10.0;
    }

    if !stream.is_empty() {
        pages.push(stream);
    }

    // Assemble minimal valid PDF 1.4 object table.
    let mut pdf = Vec::<u8>::new();
    let mut offsets: Vec<usize> = vec![0];
    let push_obj = |buf: &mut Vec<u8>, offs: &mut Vec<usize>, id: usize, body: &[u8]| {
        offs.push(buf.len());
        buf.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
        buf.extend_from_slice(body);
        buf.extend_from_slice(b"\nendobj\n");
    };

    pdf.extend_from_slice(b"%PDF-1.4\n");
    // 1: Catalog, 2: Pages, 3: Helvetica font
    push_obj(&mut pdf, &mut offsets, 1, b"<< /Type /Catalog /Pages 2 0 R >>");
    let page_kids: String = (0..pages.len()).map(|i| format!("{} 0 R ", 4 + i * 2)).collect();
    push_obj(&mut pdf, &mut offsets, 2, format!("<< /Type /Pages /Kids [ {page_kids}] /Count {} >>", pages.len()).as_bytes());
    push_obj(&mut pdf, &mut offsets, 3, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");

    for (i, content) in pages.iter().enumerate() {
        let page_id = 4 + i * 2;
        let stream_id = page_id + 1;
        let page_dict = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w:.0} {page_h:.0}] /Resources << /Font << /F1 3 0 R >> >> /Contents {stream_id} 0 R >>"
        );
        push_obj(&mut pdf, &mut offsets, page_id, page_dict.as_bytes());
        let mut s_obj = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
        s_obj.extend_from_slice(content.as_bytes());
        s_obj.extend_from_slice(b"endstream");
        push_obj(&mut pdf, &mut offsets, stream_id, &s_obj);
    }

    let xref_pos = pdf.len();
    let mut tail = String::new();
    let _ = writeln!(tail, "xref\n0 {}", offsets.len());
    let _ = writeln!(tail, "0000000000 65535 f ");
    for off in offsets.iter().skip(1) {
        let _ = writeln!(tail, "{off:010} 00000 n ");
    }
    let _ = write!(tail, "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n", offsets.len());
    pdf.extend_from_slice(tail.as_bytes());
    pdf
}

fn draw_bar_diagram(ui: &mut egui::Ui, bar: &NestedBar, title: &str, use_inches: bool, tokens: &Tokens) {
    let sc = unit_scale(use_inches);
    let ul = unit_label(use_inches);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(title).strong().color(tokens.text));
        if bar.used_as_full_bar {
            ui.label(
                egui::RichText::new(format!("  ·  {}  ·  FULL BAR — USE AS-IS (0 cuts)", bar.stock_id))
                    .small()
                    .strong()
                    .color(Color32::from_rgb(56, 198, 120)),
            );
        } else {
            let tag = if bar.is_remnant { " [REMNANT STOCK]" } else { "" };
            let rem_lbl = if bar.is_reusable_remnant {
                format!("Reusable remnant: {:.1} {ul}", bar.waste_mm / sc)
            } else {
                format!("Scrap: {:.1} {ul}", bar.waste_mm / sc)
            };
            let rem_color = if bar.is_reusable_remnant { Color32::from_rgb(56, 178, 108) } else { Color32::from_rgb(220, 96, 86) };
            ui.label(egui::RichText::new(format!("{}{tag}  ·  Util: {:.1}%  ·  ", bar.stock_id, bar.utilization_pct)).small().color(tokens.text_dim));
            ui.label(egui::RichText::new(rem_lbl).small().color(rem_color));
        }
    });

    let avail_w = ui.available_width().max(260.0);
    let bar_h = 30.0;
    let (rect, _resp) = ui.allocate_exact_size(vec2(avail_w, bar_h), egui::Sense::hover());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, 3.0, Color32::from_rgb(38, 42, 50));
    painter.rect_stroke(rect, 3.0, Stroke::new(1.0, Color32::from_rgb(80, 88, 102)), egui::StrokeKind::Inside);

    if bar.stock_length_mm <= 1e-6 {
        return;
    }
    let px_per_mm = rect.width() / (bar.stock_length_mm as f32);

    // Trim zones (left & right).
    if bar.trim_left_mm > 0.1 {
        let r = Rect::from_min_max(rect.min, pos2(rect.min.x + (bar.trim_left_mm as f32) * px_per_mm, rect.max.y));
        painter.rect_filled(r, 0.0, Color32::from_rgb(70, 74, 82));
    }
    if bar.trim_right_mm > 0.1 {
        let r = Rect::from_min_max(pos2(rect.max.x - (bar.trim_right_mm as f32) * px_per_mm, rect.min.y), rect.max);
        painter.rect_filled(r, 0.0, Color32::from_rgb(70, 74, 82));
    }

    // Placed pieces.
    for cut in &bar.cuts {
        let x0 = rect.min.x + (cut.start_mm as f32) * px_per_mm;
        let x1 = x0 + ((cut.length_mm as f32) * px_per_mm).max(2.0);
        let cr = Rect::from_min_max(pos2(x0, rect.min.y + 2.0), pos2(x1.min(rect.max.x), rect.max.y - 2.0));
        painter.rect_filled(cr, 2.0, piece_color(&cut.piece_id));
        painter.rect_stroke(cr, 2.0, Stroke::new(0.8, Color32::from_rgba_unmultiplied(255, 255, 255, 110)), egui::StrokeKind::Inside);
        if cr.width() > 38.0 {
            let label =
                if cr.width() > 86.0 { format!("{} ({:.0})", cut.piece_id, cut.length_mm / sc) } else { format!("{:.0}", cut.length_mm / sc) };
            painter.text(cr.center(), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(11.0), Color32::WHITE);
        }
        if cr.width() > 96.0 && ((cut.angle_left_deg - 90.0).abs() > 0.5 || (cut.angle_right_deg - 90.0).abs() > 0.5) {
            painter.text(
                Pos2::new(cr.min.x + 4.0, cr.min.y + 3.0),
                egui::Align2::LEFT_TOP,
                format!("{:.0}°", cut.angle_left_deg),
                egui::FontId::proportional(8.5),
                Color32::from_rgba_unmultiplied(255, 255, 255, 210),
            );
            painter.text(
                Pos2::new(cr.max.x - 4.0, cr.min.y + 3.0),
                egui::Align2::RIGHT_TOP,
                format!("{:.0}°", cut.angle_right_deg),
                egui::FontId::proportional(8.5),
                Color32::from_rgba_unmultiplied(255, 255, 255, 210),
            );
        }
    }

    // Leftover band.
    if bar.waste_mm > 0.5 {
        let wx0 = rect.max.x - ((bar.trim_right_mm + bar.waste_mm) as f32) * px_per_mm;
        let wx1 = rect.max.x - (bar.trim_right_mm as f32) * px_per_mm;
        let wr = Rect::from_min_max(pos2(wx0.max(rect.min.x), rect.min.y + 2.0), pos2(wx1.max(wx0 + 1.0), rect.max.y - 2.0));
        let fill = if bar.is_reusable_remnant {
            Color32::from_rgba_unmultiplied(46, 160, 100, 165)
        } else {
            Color32::from_rgba_unmultiplied(210, 72, 68, 165)
        };
        painter.rect_filled(wr, 2.0, fill);
        if wr.width() > 36.0 {
            painter.text(
                wr.center(),
                egui::Align2::CENTER_CENTER,
                format!("{:.0}", bar.waste_mm / sc),
                egui::FontId::proportional(10.0),
                Color32::WHITE,
            );
        }
    }
    ui.add_space(4.0);
}

/// Draws a clean 2D scaled cross-section preview of a structural profile (SHS, RHS, CHS, IPE,
/// HEA, HEB, PFC, or flat/rectangular bar) with dimension and thickness callouts.
fn draw_section_preview(ui: &mut egui::Ui, profile_name: &str, wall_thickness: &str, kg_per_m: f64, use_inches: bool, tokens: &Tokens) {
    let up = profile_name.to_ascii_uppercase();
    let is_solid_round = up.contains('Ø') || up.contains("SHAFT") || up.contains("ROUND BAR") || up.contains("EN 10060");
    let is_chs = !is_solid_round && (up.contains("CHS") || up.contains("PIPE"));
    let is_shs = up.contains("SHS");
    let is_rhs = up.contains("RHS");
    let is_i_beam = up.contains("IPE") || up.contains("HEA") || up.contains("HEB") || up.contains("IB");
    let is_channel = up.contains("PFC") || up.contains("UPN") || up.contains("CHANNEL");

    // Try matching the official table first for exact geometry.
    let matched = STANDARD_PROFILES.iter().find(|sp| up.contains(&sp.name.to_ascii_uppercase()));
    let (h_mm, b_mm, t_label, std_label) = if let Some(sp) = matched {
        (sp.h_mm, sp.b_mm, sp.thickness_label, sp.standard)
    } else {
        // Fallback: parse first two numeric dimensions from strings like "~260x90" or "80x16".
        let nums: Vec<f64> =
            profile_name.split(|c: char| !c.is_ascii_digit() && c != '.').filter_map(|s| s.parse::<f64>().ok()).filter(|v| *v > 0.0).collect();
        let h = nums.first().copied().unwrap_or(100.0);
        let b = nums.get(1).copied().unwrap_or(h);
        (h, b, if wall_thickness.is_empty() { "—" } else { wall_thickness }, "Detected / Custom")
    };

    let t_num = t_label.split('/').next().and_then(|s| s.trim().parse::<f64>().ok()).unwrap_or((b_mm * 0.08).clamp(2.0, 12.0));
    let tf_num = t_label.split('/').nth(1).and_then(|s| s.trim().parse::<f64>().ok()).unwrap_or(t_num * 1.4);

    let avail_w = ui.available_width().max(180.0);
    let box_h = 112.0_f32;
    let (rect, _) = ui.allocate_exact_size(vec2(avail_w, box_h), egui::Sense::hover());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, 5.0, Color32::from_rgb(24, 28, 36));
    painter.rect_stroke(rect, 5.0, Stroke::new(1.0, tokens.border), egui::StrokeKind::Inside);

    let draw_area = Rect::from_min_max(pos2(rect.min.x + 14.0, rect.min.y + 12.0), pos2(rect.min.x + 120.0, rect.max.y - 12.0));
    let max_dim = h_mm.max(b_mm).max(1.0);
    let scale = (draw_area.width().min(draw_area.height()) / (max_dim as f32)) * 0.86;
    let c = draw_area.center();
    let pw = (b_mm as f32 * scale).max(12.0);
    let ph = (h_mm as f32 * scale).max(12.0);
    let fill = Color32::from_rgb(76, 152, 224);
    let outline = Stroke::new(1.2, Color32::from_rgb(170, 210, 250));
    let bg = Color32::from_rgb(24, 28, 36);

    if is_solid_round {
        let r_out = (ph * 0.5).max(8.0);
        painter.circle_filled(c, r_out, fill);
        painter.circle_stroke(c, r_out, outline);
    } else if is_chs {
        let r_out = (ph * 0.5).max(8.0);
        let r_in = (r_out - (t_num as f32 * scale).max(2.5)).max(r_out * 0.45);
        painter.circle_filled(c, r_out, fill);
        painter.circle_stroke(c, r_out, outline);
        painter.circle_filled(c, r_in, bg);
        painter.circle_stroke(c, r_in, outline);
    } else if is_shs || is_rhs {
        let outer = Rect::from_center_size(c, vec2(pw, ph));
        let tw = (t_num as f32 * scale).max(2.5).min(pw * 0.25).min(ph * 0.25);
        let inner = outer.shrink(tw);
        painter.rect_filled(outer, 2.0, fill);
        painter.rect_stroke(outer, 2.0, outline, egui::StrokeKind::Inside);
        if inner.width() > 2.0 && inner.height() > 2.0 {
            painter.rect_filled(inner, 1.0, bg);
            painter.rect_stroke(inner, 1.0, outline, egui::StrokeKind::Inside);
        }
    } else if is_i_beam {
        let tw = (t_num as f32 * scale).max(3.0).min(pw * 0.3);
        let tf = (tf_num as f32 * scale).max(4.0).min(ph * 0.22);
        let top = Rect::from_min_max(pos2(c.x - pw * 0.5, c.y - ph * 0.5), pos2(c.x + pw * 0.5, c.y - ph * 0.5 + tf));
        let bot = Rect::from_min_max(pos2(c.x - pw * 0.5, c.y + ph * 0.5 - tf), pos2(c.x + pw * 0.5, c.y + ph * 0.5));
        let web = Rect::from_min_max(pos2(c.x - tw * 0.5, top.max.y), pos2(c.x + tw * 0.5, bot.min.y));
        painter.rect_filled(top, 0.5, fill);
        painter.rect_filled(bot, 0.5, fill);
        painter.rect_filled(web, 0.5, fill);
        painter.rect_stroke(top, 0.5, outline, egui::StrokeKind::Inside);
        painter.rect_stroke(bot, 0.5, outline, egui::StrokeKind::Inside);
        painter.rect_stroke(web, 0.5, outline, egui::StrokeKind::Inside);
    } else if is_channel {
        let tw = (t_num as f32 * scale).max(3.0).min(pw * 0.35);
        let tf = (tf_num as f32 * scale).max(4.0).min(ph * 0.22);
        let left_web = Rect::from_min_max(pos2(c.x - pw * 0.5, c.y - ph * 0.5), pos2(c.x - pw * 0.5 + tw, c.y + ph * 0.5));
        let top = Rect::from_min_max(pos2(c.x - pw * 0.5, c.y - ph * 0.5), pos2(c.x + pw * 0.5, c.y - ph * 0.5 + tf));
        let bot = Rect::from_min_max(pos2(c.x - pw * 0.5, c.y + ph * 0.5 - tf), pos2(c.x + pw * 0.5, c.y + ph * 0.5));
        painter.rect_filled(left_web, 0.5, fill);
        painter.rect_filled(top, 0.5, fill);
        painter.rect_filled(bot, 0.5, fill);
        painter.rect_stroke(left_web, 0.5, outline, egui::StrokeKind::Inside);
        painter.rect_stroke(top, 0.5, outline, egui::StrokeKind::Inside);
        painter.rect_stroke(bot, 0.5, outline, egui::StrokeKind::Inside);
    } else {
        let solid = Rect::from_center_size(c, vec2(pw, ph));
        painter.rect_filled(solid, 1.5, fill);
        painter.rect_stroke(solid, 1.5, outline, egui::StrokeKind::Inside);
    }

    // Right-side specs summary.
    let tx = draw_area.max.x + 12.0;
    let ty = rect.min.y + 14.0;
    painter.text(pos2(tx, ty), egui::Align2::LEFT_TOP, profile_name, egui::FontId::proportional(12.5), tokens.text);
    painter.text(pos2(tx, ty + 20.0), egui::Align2::LEFT_TOP, format!("Standard: {std_label}"), egui::FontId::proportional(11.0), tokens.text_dim);
    let sc = unit_scale(use_inches);
    let ul = unit_label(use_inches);
    painter.text(
        pos2(tx, ty + 37.0),
        egui::Align2::LEFT_TOP,
        format!("Outer: {:.2} × {:.2} {ul}", h_mm / sc, b_mm / sc),
        egui::FontId::proportional(11.0),
        tokens.text,
    );
    let t_desc = if is_i_beam || is_channel { format!("tw / tf: {t_label} mm") } else { format!("Wall t: {t_label} mm") };
    painter.text(pos2(tx, ty + 54.0), egui::Align2::LEFT_TOP, t_desc, egui::FontId::proportional(11.0), Color32::from_rgb(120, 200, 145));
    painter.text(pos2(tx, ty + 71.0), egui::Align2::LEFT_TOP, format!("Mass: {kg_per_m:.2} kg/m"), egui::FontId::proportional(11.0), tokens.text_dim);
}

/// Renders the standalone **1D Profile Nesting** window when open.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut panel) = app.nest_1d_panel.take() else { return };
    if !panel.open {
        return;
    }

    let tokens = Tokens::get();
    let mut open = panel.open;
    let mut import_csv_now = false;
    let mut export_csv_now = false;
    let mut export_pdf_now = false;

    ui_kit::Container::new(ctx, ui_kit::Surface::Feature)
        .window("1D Profile Nesting")
        .id(egui::Id::unique("nest_1d_studio_v2"))
        .open(&mut open)
        .resizable(true)
        .default_size(vec2(1060.0, 640.0))
        .min_size(vec2(740.0, 420.0))
        .show(ctx, |ui| {
            let sc = unit_scale(panel.use_inches);
            let ul = unit_label(panel.use_inches);

            // Modern top action + settings card (pinned).
            egui::Frame::NONE
                .fill(tokens.panel)
                .stroke(Stroke::new(1.0, tokens.border))
                .corner_radius(6.0)
                .inner_margin(egui::Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui_kit::button(ui, "Run 1D Nest", Button::Primary).clicked() {
                            run_nest(&mut panel);
                        }
                        if ui_kit::button(ui, "Pull from Frame", Button::Normal).clicked() {
                            pull_frame_members(app, &mut panel);
                        }
                        if ui_kit::button(ui, "Detect Profiles (STEP)", Button::Normal).clicked() {
                            detect_step_profiles(app, &mut panel);
                        }
                        if ui_kit::button(ui, "Import CSV…", Button::Normal).clicked() {
                            import_csv_now = true;
                        }
                        if ui_kit::button(ui, "New Job", Button::Normal).clicked() {
                            panel.pieces.clear();
                            panel.last_result = None;
                            panel.active_group = 0;
                            panel.status = Some("Cleared pieces and results.".to_string());
                            panel.error = None;
                        }
                        if let Some(res) = panel.last_result.clone() {
                            ui.separator();
                            if ui_kit::button(ui, "Copy Quote List", Button::Normal)
                                .on_hover_text("Copy tab-separated Material/RFQ summary (ready to paste into Excel or email)")
                                .clicked()
                            {
                                let tsv = build_rfq_tsv(&res, panel.use_inches);
                                ctx.copy_text(tsv);
                                panel.status = Some("Copied Material / RFQ quote list to clipboard (Excel & email ready).".to_string());
                                panel.error = None;
                            }
                            if ui_kit::button(ui, "Export CSV…", Button::Normal).clicked() {
                                export_csv_now = true;
                            }
                            if ui_kit::button(ui, "Export PDF…", Button::Normal).clicked() {
                                export_pdf_now = true;
                            }
                        }
                    });
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new("Units:").small().color(tokens.text_dim));
                        if ui.selectable_label(!panel.use_inches, "mm").clicked() {
                            panel.use_inches = false;
                        }
                        if ui.selectable_label(panel.use_inches, "in").clicked() {
                            panel.use_inches = true;
                        }
                        ui.separator();

                        ui.label(egui::RichText::new("Set Qty:").small().color(tokens.text_dim));
                        ui.add_sized([48.0, 20.0], egui::DragValue::new(&mut panel.set_multiplier).range(1..=10000).speed(0.2));

                        ui.label(egui::RichText::new(format!("Kerf ({ul}):")).small().color(tokens.text_dim));
                        let mut kerf_d = panel.kerf_mm / sc;
                        if ui.add_sized([50.0, 20.0], egui::DragValue::new(&mut kerf_d).range(0.0..=50.0).speed(0.1)).changed() {
                            panel.kerf_mm = kerf_d * sc;
                        }

                        ui.label(egui::RichText::new(format!("Remnant min ({ul}):")).small().color(tokens.text_dim));
                        let mut rem_d = panel.remnant_min_mm / sc;
                        if ui.add_sized([60.0, 20.0], egui::DragValue::new(&mut rem_d).range(0.0..=10000.0).speed(5.0)).changed() {
                            panel.remnant_min_mm = rem_d * sc;
                        }

                        ui.checkbox(&mut panel.prefer_remnants, "Use remnants first");
                        ui.checkbox(&mut panel.allow_full_bar_use, "Use full bar (no cut)").on_hover_text(
                            "If a square-cut piece matches a stock bar's full length, use it directly with 0 saw cuts and no end trim.",
                        );
                        ui.checkbox(&mut panel.miter_nesting, "Miter nesting");
                        ui.separator();
                        ui.label(egui::RichText::new("Std:").small().color(tokens.text_dim));
                        let sel_std = STANDARD_LIBRARIES.get(panel.standard_library_idx).copied().unwrap_or("All");
                        egui::ComboBox::from_id_salt("nest1d_std_lib").selected_text(sel_std).width(96.0).show_ui(ui, |ui| {
                            for (idx, name) in STANDARD_LIBRARIES.iter().enumerate() {
                                ui.selectable_value(&mut panel.standard_library_idx, idx, *name);
                            }
                        });
                        if panel.miter_nesting {
                            ui.label(egui::RichText::new(format!("W ({ul}):")).small().color(tokens.text_dim));
                            let mut pw = panel.profile_width_mm / sc;
                            if ui.add_sized([50.0, 20.0], egui::DragValue::new(&mut pw).range(0.0..=500.0).speed(1.0)).changed() {
                                panel.profile_width_mm = pw * sc;
                            }
                        }
                    });
                });

            if let Some(err) = &panel.error {
                ui.add_space(3.0);
                ui.label(egui::RichText::new(err).small().color(Color32::from_rgb(235, 95, 85)));
            }
            if let Some(msg) = &panel.status {
                ui.add_space(3.0);
                ui.label(egui::RichText::new(msg).small().color(tokens.text_dim));
            }
            ui.add_space(6.0);

            // Side-by-side modern cards (Stock Bars | Cut Pieces) with aligned single-value columns.
            let avail = ui.available_width();
            let item_sp = ui.spacing().item_spacing.x;
            let frame_pad = 24.0; // inner_margin(10)*2 + stroke(1)*2 + 2px slack
            let left_w = ((avail - item_sp) * 0.39 - frame_pad).max(310.0);
            let right_w = ((avail - item_sp) * 0.61 - frame_pad).max(380.0);

            ui.horizontal_top(|ui| {
                // LEFT CARD: Stock Bars
                egui::Frame::NONE
                    .fill(tokens.panel)
                    .stroke(Stroke::new(1.0, tokens.border))
                    .corner_radius(6.0)
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(left_w);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new("STOCK BARS").size(12.5).strong().color(tokens.text));
                                if ui.small_button("+ Standard").clicked() {
                                    panel.stock_bars.push(StockBarRow {
                                        enabled: true,
                                        id: "6000 mm".into(),
                                        length_mm: 6000.0,
                                        trim_left_mm: 10.0,
                                        trim_right_mm: 10.0,
                                        quantity: 0,
                                        cost_per_bar: 0.0,
                                        is_remnant: false,
                                    });
                                }
                                if ui.small_button("+ Remnant").on_hover_text("Add a leftover workshop piece to consume before new bars").clicked() {
                                    panel.stock_bars.push(StockBarRow {
                                        enabled: true,
                                        id: "Remnant".into(),
                                        length_mm: 2500.0,
                                        trim_left_mm: 0.0,
                                        trim_right_mm: 0.0,
                                        quantity: 1,
                                        cost_per_bar: 0.0,
                                        is_remnant: true,
                                    });
                                }
                            });
                            ui.add_space(3.0);
                            // Quick custom stock length creator.
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                ui.label(egui::RichText::new("Custom:").small().color(tokens.text_dim));
                                let mut clen = panel.custom_stock_len_mm / sc;
                                if ui.add_sized([62.0, 20.0], egui::DragValue::new(&mut clen).range(1.0..=50000.0).speed(50.0)).changed() {
                                    panel.custom_stock_len_mm = clen * sc;
                                }
                                ui.label(egui::RichText::new("Qty:").small().color(tokens.text_dim));
                                ui.add_sized([40.0, 20.0], egui::DragValue::new(&mut panel.custom_stock_qty).range(0..=10000).speed(0.2))
                                    .on_hover_text("0 = unlimited");
                                if ui.small_button("+ Add Length").clicked() {
                                    let len = panel.custom_stock_len_mm.max(1.0);
                                    let ul_lbl = unit_label(panel.use_inches);
                                    let disp = if panel.use_inches { format!("{:.1} {ul_lbl}", len / sc) } else { format!("{len:.0} mm") };
                                    panel.stock_bars.push(StockBarRow {
                                        enabled: true,
                                        id: disp,
                                        length_mm: len,
                                        trim_left_mm: 10.0,
                                        trim_right_mm: 10.0,
                                        quantity: panel.custom_stock_qty,
                                        cost_per_bar: 0.0,
                                        is_remnant: false,
                                    });
                                }
                            });
                            ui.add_space(4.0);
                            egui::ScrollArea::horizontal().id_salt("nest1d_stocks_h").show(ui, |ui| {
                                ui.vertical(|ui| {
                                    // Pinned stock bar header row.
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        ui.add_sized(
                                            [24.0, 18.0],
                                            egui::Label::new(egui::RichText::new("Use").size(11.5).strong().color(tokens.text)),
                                        );
                                        ui.add_sized(
                                            [80.0, 18.0],
                                            egui::Label::new(egui::RichText::new("Label").size(11.5).strong().color(tokens.text)),
                                        );
                                        ui.add_sized(
                                            [60.0, 18.0],
                                            egui::Label::new(egui::RichText::new(format!("Len ({ul})")).size(11.5).strong().color(tokens.text)),
                                        );
                                        ui.add_sized(
                                            [44.0, 18.0],
                                            egui::Label::new(egui::RichText::new("Trim L").size(11.5).strong().color(tokens.text)),
                                        );
                                        ui.add_sized(
                                            [44.0, 18.0],
                                            egui::Label::new(egui::RichText::new("Trim R").size(11.5).strong().color(tokens.text)),
                                        );
                                        ui.add_sized(
                                            [40.0, 18.0],
                                            egui::Label::new(egui::RichText::new("Qty").size(11.5).strong().color(tokens.text)),
                                        );
                                        ui.add_sized(
                                            [30.0, 18.0],
                                            egui::Label::new(egui::RichText::new("Rem").size(11.5).strong().color(tokens.text)),
                                        );
                                    });
                                    let stock_h = (panel.input_table_h - 140.0).max(80.0);
                                    egui::ScrollArea::vertical().id_salt("nest1d_stocks_v").max_height(stock_h).auto_shrink([false, true]).show(
                                        ui,
                                        |ui| {
                                            let mut rm_idx = None;
                                            for (i, s) in panel.stock_bars.iter_mut().enumerate() {
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 6.0;
                                                    ui.add_sized([24.0, 22.0], egui::Checkbox::without_text(&mut s.enabled));
                                                    ui.add_sized([80.0, 22.0], egui::TextEdit::singleline(&mut s.id));
                                                    let mut len_d = s.length_mm / sc;
                                                    if ui
                                                        .add_sized([60.0, 22.0], egui::DragValue::new(&mut len_d).range(1.0..=50000.0).speed(10.0))
                                                        .changed()
                                                    {
                                                        s.length_mm = len_d * sc;
                                                    }
                                                    let mut tl = s.trim_left_mm / sc;
                                                    if ui
                                                        .add_sized([44.0, 22.0], egui::DragValue::new(&mut tl).range(0.0..=500.0).speed(1.0))
                                                        .changed()
                                                    {
                                                        s.trim_left_mm = tl * sc;
                                                    }
                                                    let mut tr = s.trim_right_mm / sc;
                                                    if ui
                                                        .add_sized([44.0, 22.0], egui::DragValue::new(&mut tr).range(0.0..=500.0).speed(1.0))
                                                        .changed()
                                                    {
                                                        s.trim_right_mm = tr * sc;
                                                    }
                                                    ui.add_sized([40.0, 22.0], egui::DragValue::new(&mut s.quantity).range(0..=10000).speed(0.2))
                                                        .on_hover_text("0 = unlimited");
                                                    ui.add_sized([30.0, 22.0], egui::Checkbox::without_text(&mut s.is_remnant));
                                                    if ui.small_button("×").clicked() {
                                                        rm_idx = Some(i);
                                                    }
                                                });
                                            }
                                            if let Some(i) = rm_idx {
                                                panel.stock_bars.remove(i);
                                            }
                                        },
                                    );
                                });
                            });

                            ui.add_space(6.0);
                            ui.label(egui::RichText::new("SECTION PREVIEW").size(12.5).strong().color(tokens.text));
                            ui.add_space(3.0);
                            let preview_info = panel
                                .selected_piece
                                .and_then(|idx| panel.pieces.get(idx))
                                .or_else(|| panel.pieces.first())
                                .map(|p| (p.profile.clone(), p.wall_thickness.clone(), p.weight_kg_per_m));
                            if let Some((pname, wt, kgm)) = preview_info {
                                draw_section_preview(ui, &pname, &wt, kgm, panel.use_inches, &tokens);
                            } else {
                                ui.label(egui::RichText::new("Select a cut piece row to preview its cross-section.").small().color(tokens.text_dim));
                            }

                            // Live RFQ / Nesting Summary Report filling the space under Section Preview.
                            ui.add_space(8.0);
                            if let Some(res_snap) = panel.last_result.clone() {
                                let rfq = build_rfq_rows(&res_snap);
                                let tot_m: f64 = rfq.iter().map(|r| r.total_length_m).sum();
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new("NESTING SUMMARY / RFQ").size(12.5).strong().color(tokens.text));
                                    ui.label(
                                        egui::RichText::new(format!("({} bars · {:.1} kg)", res_snap.total_bars, res_snap.total_weight_kg))
                                            .size(11.5)
                                            .strong()
                                            .color(tokens.accent),
                                    );
                                });
                                ui.add_space(3.0);
                                let summary_h = (panel.input_table_h - 190.0).max(110.0);
                                egui::Frame::NONE
                                    .fill(Color32::from_rgb(24, 28, 36))
                                    .stroke(Stroke::new(1.0, tokens.border))
                                    .corner_radius(5.0)
                                    .inner_margin(egui::Margin::symmetric(8, 6))
                                    .show(ui, |ui| {
                                        // Header row
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            ui.add_sized(
                                                [165.0, 18.0],
                                                egui::Label::new(egui::RichText::new("Profile").size(11.5).strong().color(tokens.text)),
                                            );
                                            ui.add_sized(
                                                [48.0, 18.0],
                                                egui::Label::new(egui::RichText::new("Len").size(11.5).strong().color(tokens.text)),
                                            );
                                            ui.add_sized(
                                                [34.0, 18.0],
                                                egui::Label::new(egui::RichText::new("Bars").size(11.5).strong().color(tokens.text)),
                                            );
                                            ui.add_sized(
                                                [46.0, 18.0],
                                                egui::Label::new(egui::RichText::new("m").size(11.5).strong().color(tokens.text)),
                                            );
                                            ui.add_sized(
                                                [54.0, 18.0],
                                                egui::Label::new(egui::RichText::new("kg").size(11.5).strong().color(tokens.text)),
                                            );
                                            ui.add_sized(
                                                [42.0, 18.0],
                                                egui::Label::new(egui::RichText::new("Util").size(11.5).strong().color(tokens.text)),
                                            );
                                        });
                                        ui.separator();
                                        egui::ScrollArea::vertical()
                                            .id_salt("nest1d_rfq_summary")
                                            .max_height(summary_h)
                                            .auto_shrink([false, true])
                                            .show(ui, |ui| {
                                                for r in &rfq {
                                                    let u_color = if r.utilization_pct >= 85.0 {
                                                        Color32::from_rgb(76, 206, 128)
                                                    } else if r.utilization_pct >= 65.0 {
                                                        Color32::from_rgb(235, 184, 76)
                                                    } else {
                                                        Color32::from_rgb(235, 98, 90)
                                                    };
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 6.0;
                                                        let clicked = ui
                                                            .add_sized(
                                                                [165.0, 18.0],
                                                                egui::Button::new(egui::RichText::new(&r.profile).size(10.5).color(tokens.text))
                                                                    .frame(false)
                                                                    .truncate(),
                                                            )
                                                            .on_hover_text("Click to jump to this profile's bar layout")
                                                            .clicked();
                                                        if clicked {
                                                            if let Some(gi) = res_snap.groups.iter().position(|g| g.profile == r.profile) {
                                                                panel.active_group = gi;
                                                            }
                                                            if let Some(pi) =
                                                                panel.pieces.iter().position(|p| p.profile.eq_ignore_ascii_case(&r.profile))
                                                            {
                                                                panel.selected_piece = Some(pi);
                                                            }
                                                        }
                                                        ui.add_sized(
                                                            [48.0, 18.0],
                                                            egui::Label::new(
                                                                egui::RichText::new(format!("{:.0}", r.stock_length_mm / sc))
                                                                    .size(10.5)
                                                                    .color(tokens.text_dim),
                                                            ),
                                                        );
                                                        ui.add_sized(
                                                            [34.0, 18.0],
                                                            egui::Label::new(egui::RichText::new(format!("{}", r.bar_count)).size(10.5).strong()),
                                                        );
                                                        ui.add_sized(
                                                            [46.0, 18.0],
                                                            egui::Label::new(
                                                                egui::RichText::new(format!("{:.1}", r.total_length_m))
                                                                    .size(10.5)
                                                                    .color(tokens.text_dim),
                                                            ),
                                                        );
                                                        ui.add_sized(
                                                            [54.0, 18.0],
                                                            egui::Label::new(egui::RichText::new(format!("{:.1}", r.weight_kg)).size(10.5)),
                                                        );
                                                        ui.add_sized(
                                                            [42.0, 18.0],
                                                            egui::Label::new(
                                                                egui::RichText::new(format!("{:.0}%", r.utilization_pct)).size(10.5).color(u_color),
                                                            ),
                                                        );
                                                    });
                                                }
                                            });
                                        ui.separator();
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            ui.add_sized(
                                                [219.0, 16.0],
                                                egui::Label::new(egui::RichText::new("TOTAL").size(10.5).strong().color(tokens.accent)),
                                            );
                                            ui.add_sized(
                                                [34.0, 16.0],
                                                egui::Label::new(egui::RichText::new(format!("{}", res_snap.total_bars)).size(10.5).strong()),
                                            );
                                            ui.add_sized(
                                                [46.0, 16.0],
                                                egui::Label::new(egui::RichText::new(format!("{tot_m:.1}")).size(10.5).strong()),
                                            );
                                            ui.add_sized(
                                                [54.0, 16.0],
                                                egui::Label::new(egui::RichText::new(format!("{:.1}", res_snap.total_weight_kg)).size(10.5).strong()),
                                            );
                                            ui.add_sized(
                                                [42.0, 16.0],
                                                egui::Label::new(
                                                    egui::RichText::new(format!("{:.0}%", res_snap.total_utilization_pct))
                                                        .size(10.5)
                                                        .strong()
                                                        .color(tokens.accent),
                                                ),
                                            );
                                        });
                                    });
                            } else {
                                ui.label(egui::RichText::new("NESTING SUMMARY / RFQ").size(12.5).strong().color(tokens.text));
                                ui.label(
                                    egui::RichText::new("Click Run 1D Nest to display the live purchase & utilization summary here.")
                                        .size(11.0)
                                        .color(tokens.text_dim),
                                );
                            }
                        });
                    });

                // RIGHT CARD: Cut Pieces
                egui::Frame::NONE
                    .fill(tokens.panel)
                    .stroke(Stroke::new(1.0, tokens.border))
                    .corner_radius(6.0)
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(right_w);
                        ui.vertical(|ui| {
                            let base_pcs: usize = panel.pieces.iter().map(|p| p.quantity).sum();
                            let total_pcs = base_pcs.saturating_mul(panel.set_multiplier.max(1));
                            let counts_txt = if panel.set_multiplier > 1 {
                                format!("· {} rows · {base_pcs} pcs × {} = {total_pcs} pcs", panel.pieces.len(), panel.set_multiplier)
                            } else {
                                format!("· {} rows · {total_pcs} pcs", panel.pieces.len())
                            };
                            let est_rows_h = (panel.pieces.len() as f32) * 26.0;
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new("CUT PIECES").size(12.5).strong().color(tokens.text));
                                ui.label(egui::RichText::new(counts_txt).size(11.5).strong().color(tokens.accent));
                                if ui.small_button("+ Add Piece").clicked() {
                                    let next = panel.pieces.len() + 1;
                                    let profile = panel.pieces.last().map_or_else(|| "40x40x2".to_string(), |p| p.profile.clone());
                                    panel.pieces.push(PieceRow {
                                        id: format!("P{next}"),
                                        profile,
                                        wall_thickness: "—".into(),
                                        length_mm: 1000.0,
                                        quantity: 1,
                                        angle_left_deg: 90.0,
                                        angle_right_deg: 90.0,
                                        reversible: true,
                                        weight_kg_per_m: 0.0,
                                    });
                                }
                                if est_rows_h > panel.input_table_h + 12.0 {
                                    ui.label(egui::RichText::new("↕ Scroll list").small().color(tokens.accent));
                                }
                            });
                            ui.add_space(4.0);
                            egui::ScrollArea::horizontal().id_salt("nest1d_pieces_h").show(ui, |ui| {
                                ui.vertical(|ui| {
                                    // Pinned cut pieces column headers with Excel-style draggable column dividers.
                                    let len_hdr = format!("Len ({ul})");
                                    let headers: [&str; 8] = ["ID", "Standard Profile", "t / tw-tf", &len_hdr, "Qty", "∠L°", "∠R°", "kg/m"];
                                    let min_ws: [f32; 8] = [56.0, 96.0, 44.0, 44.0, 32.0, 32.0, 32.0, 36.0];
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 1.0;
                                        ui.add_sized([24.0, 20.0], egui::Label::new(egui::RichText::new("#").size(11.5).strong().color(tokens.text)));
                                        ui.add_sized(
                                            [22.0, 20.0],
                                            egui::Label::new(egui::RichText::new("View").size(11.5).strong().color(tokens.text)),
                                        );
                                        ui.add_space(4.0);
                                        for col in 0..8 {
                                            ui.add_sized(
                                                [panel.piece_col_widths[col], 20.0],
                                                egui::Label::new(egui::RichText::new(headers[col]).size(11.5).strong().color(tokens.text)).truncate(),
                                            );
                                            let (div_r, div_resp) = ui.allocate_exact_size(vec2(5.0, 20.0), egui::Sense::click_and_drag());
                                            if div_resp.dragged() {
                                                panel.piece_col_widths[col] =
                                                    (panel.piece_col_widths[col] + div_resp.drag_delta().x).clamp(min_ws[col], 440.0);
                                            }
                                            let div_color = if div_resp.hovered() || div_resp.dragged() { tokens.accent } else { tokens.border };
                                            let cx = div_r.center().x;
                                            ui.painter().line_segment(
                                                [pos2(cx, div_r.min.y + 3.0), pos2(cx, div_r.max.y - 3.0)],
                                                Stroke::new(1.0, div_color),
                                            );
                                            div_resp.on_hover_cursor(egui::CursorIcon::ResizeHorizontal).on_hover_text("Drag to resize column");
                                        }
                                    });
                                    let cw = panel.piece_col_widths;
                                    egui::ScrollArea::vertical()
                                        .id_salt("nest1d_pieces_v")
                                        .max_height(panel.input_table_h)
                                        .auto_shrink([false, true])
                                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                                        .show(ui, |ui| {
                                            let mut rm_idx = None;
                                            for (i, p) in panel.pieces.iter_mut().enumerate() {
                                                let is_sel = panel.selected_piece == Some(i);
                                                let is_std = !p.profile.trim().starts_with('~')
                                                    && (p.profile.contains("(EN ")
                                                        || p.profile.contains("(AISC")
                                                        || p.profile.contains("(ASTM")
                                                        || p.profile.contains("(GOST")
                                                        || p.profile.contains("(JIS")
                                                        || STANDARD_PROFILES
                                                            .iter()
                                                            .any(|sp| p.profile.to_ascii_uppercase().contains(&sp.name.to_ascii_uppercase())));
                                                let badge_color =
                                                    if is_std { Color32::from_rgb(56, 198, 120) } else { Color32::from_rgb(235, 95, 85) };
                                                let badge_tip = if is_std {
                                                    "Matched official standard profile (click to preview cross-section)"
                                                } else {
                                                    "No official EN standard match — custom profile or sheet-metal part"
                                                };
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 6.0;
                                                    ui.add_sized(
                                                        [22.0, 22.0],
                                                        egui::Label::new(egui::RichText::new(format!("{}", i + 1)).size(11.0).color(tokens.text_dim)),
                                                    );
                                                    let dot_text = egui::RichText::new("●").color(badge_color);
                                                    if ui
                                                        .add_sized([22.0, 22.0], egui::Button::selectable(is_sel, dot_text))
                                                        .on_hover_text(badge_tip)
                                                        .clicked()
                                                    {
                                                        panel.selected_piece = Some(i);
                                                    }
                                                    let id_resp = ui.add_sized([cw[0], 22.0], egui::TextEdit::singleline(&mut p.id));
                                                    let pr_resp = ui
                                                        .add_sized(
                                                            [cw[1], 22.0],
                                                            egui::TextEdit::singleline(&mut p.profile).text_color(if is_std {
                                                                Color32::from_rgb(138, 224, 168)
                                                            } else {
                                                                Color32::from_rgb(245, 138, 128)
                                                            }),
                                                        )
                                                        .on_hover_text(badge_tip);
                                                    if id_resp.gained_focus() || pr_resp.gained_focus() {
                                                        panel.selected_piece = Some(i);
                                                    }
                                                    ui.add_sized([cw[2], 22.0], egui::TextEdit::singleline(&mut p.wall_thickness))
                                                        .on_hover_text("Wall thickness (SHS/RHS/CHS) or web/flange tw/tf (IPE/HEA/HEB/PFC) in mm");
                                                    let mut len_d = p.length_mm / sc;
                                                    if ui
                                                        .add_sized([cw[3], 22.0], egui::DragValue::new(&mut len_d).range(1.0..=50000.0).speed(5.0))
                                                        .changed()
                                                    {
                                                        p.length_mm = len_d * sc;
                                                    }
                                                    ui.add_sized([cw[4], 22.0], egui::DragValue::new(&mut p.quantity).range(0..=100000).speed(0.2));
                                                    ui.add_sized(
                                                        [cw[5], 22.0],
                                                        egui::DragValue::new(&mut p.angle_left_deg).range(15.0..=165.0).speed(1.0),
                                                    );
                                                    ui.add_sized(
                                                        [cw[6], 22.0],
                                                        egui::DragValue::new(&mut p.angle_right_deg).range(15.0..=165.0).speed(1.0),
                                                    );
                                                    ui.add_sized(
                                                        [cw[7], 22.0],
                                                        egui::DragValue::new(&mut p.weight_kg_per_m).range(0.0..=500.0).speed(0.1),
                                                    );
                                                    if ui.small_button("×").clicked() {
                                                        rm_idx = Some(i);
                                                    }
                                                });
                                            }
                                            if let Some(i) = rm_idx {
                                                panel.pieces.remove(i);
                                                if panel.selected_piece == Some(i) {
                                                    panel.selected_piece = None;
                                                }
                                            }
                                        });
                                });
                            });
                        });
                    });
            });

            // Draggable horizontal splitter to resize Stock Bars / Cut Pieces height freely.
            let splitter_w = ui.available_width().max(120.0);
            let (splitter_rect, splitter_resp) = ui.allocate_exact_size(vec2(splitter_w, 8.0), egui::Sense::click_and_drag());
            if splitter_resp.dragged() {
                panel.input_table_h = (panel.input_table_h + splitter_resp.drag_delta().y).clamp(110.0, 620.0);
            }
            let splitter_color = if splitter_resp.hovered() || splitter_resp.dragged() { tokens.accent } else { tokens.border };
            let cy = splitter_rect.center().y;
            ui.painter().line_segment(
                [pos2(splitter_rect.center().x - 36.0, cy), pos2(splitter_rect.center().x + 36.0, cy)],
                Stroke::new(2.0, splitter_color),
            );
            splitter_resp.on_hover_cursor(egui::CursorIcon::ResizeVertical);

            // Modern Cost strip card.
            ui.add_space(6.0);
            egui::Frame::NONE
                .fill(tokens.panel)
                .stroke(Stroke::new(1.0, tokens.border))
                .corner_radius(6.0)
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new("COST").size(12.5).strong().color(tokens.text));
                        for (i, c) in CURRENCIES.iter().enumerate() {
                            if ui.selectable_label(panel.currency_idx == i, *c).clicked() {
                                panel.currency_idx = i;
                            }
                        }
                        ui.separator();
                        ui.label(egui::RichText::new("Price/kg:").small().color(tokens.text_dim));
                        ui.add_sized([52.0, 20.0], egui::DragValue::new(&mut panel.fallback_price_per_kg).range(0.0..=500.0).speed(0.05));
                        ui.label(egui::RichText::new("Cost/cut:").small().color(tokens.text_dim));
                        ui.add_sized([48.0, 20.0], egui::DragValue::new(&mut panel.cost_per_cut).range(0.0..=100.0).speed(0.05));
                        ui.label(egui::RichText::new("Labor/hr:").small().color(tokens.text_dim));
                        ui.add_sized([52.0, 20.0], egui::DragValue::new(&mut panel.labor_rate_per_hour).range(0.0..=500.0).speed(1.0));
                        ui.label(egui::RichText::new("Sec/cut:").small().color(tokens.text_dim));
                        ui.add_sized([48.0, 20.0], egui::DragValue::new(&mut panel.sec_per_cut).range(0.0..=600.0).speed(1.0));
                    });
                });

            ui.add_space(6.0);

            // Results card — ScrollArea with auto_shrink([false, false]) lets the user freely
            // drag the window larger or smaller in BOTH width and height!
            let Some(res) = panel.last_result.clone() else {
                egui::ScrollArea::vertical().id_salt("nest1d_empty").auto_shrink([false, false]).show(ui, |ui| {
                    egui::Frame::NONE
                        .fill(tokens.panel)
                        .stroke(Stroke::new(1.0, tokens.border))
                        .corner_radius(6.0)
                        .inner_margin(egui::Margin::symmetric(16, 20))
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new("Configure stock bars and cut pieces (or click Detect Profiles (STEP)), then click Run 1D Nest.")
                                    .color(tokens.text_dim),
                            );
                        });
                });
                return;
            };

            let cur = CURRENCIES.get(panel.currency_idx).copied().unwrap_or("€");
            let (mat_cost, op_cost, total_cost) = compute_total_cost(&panel, &res);

            egui::Frame::NONE
                .fill(tokens.panel)
                .stroke(Stroke::new(1.0, tokens.border))
                .corner_radius(6.0)
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(format!("Bars: {}", res.total_bars)).strong());
                        ui.separator();
                        ui.label(format!("Utilization: {:.1}%", res.total_utilization_pct));
                        ui.separator();
                        ui.label(format!("Remnant: {:.2} m", res.total_remnant_mm / 1000.0));
                        ui.separator();
                        ui.label(format!("Scrap: {:.2} m", res.total_scrap_mm / 1000.0));
                        ui.separator();
                        ui.label(format!("Saw Cuts: {}", res.total_saw_cuts));
                        ui.separator();
                        ui.label(format!("Weight: {:.1} kg", res.total_weight_kg));
                        ui.separator();
                        ui.label(
                            egui::RichText::new(format!("Est. Cost: {total_cost:.2} {cur} (mat {mat_cost:.2} + cut {op_cost:.2})"))
                                .strong()
                                .color(tokens.accent),
                        );
                        if res.unplaced_count > 0 {
                            ui.separator();
                            ui.label(egui::RichText::new(format!("Unplaced: {}", res.unplaced_count)).color(Color32::from_rgb(235, 95, 85)).strong());
                        }
                    });

                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        for (gi, g) in res.groups.iter().enumerate() {
                            let lbl = format!("{} ({} bars · {:.1}%)", g.profile, g.bars.len(), g.utilization_pct);
                            if ui.selectable_label(panel.active_group == gi, lbl).clicked() {
                                panel.active_group = gi;
                                if let Some(pi) = panel.pieces.iter().position(|p| p.profile.eq_ignore_ascii_case(&g.profile)) {
                                    panel.selected_piece = Some(pi);
                                }
                            }
                        }
                        ui.separator();
                        ui.checkbox(&mut panel.show_all_bars, "Expand all bars");
                    });

                    if let Some(group) = res.groups.get(panel.active_group) {
                        ui.add_space(4.0);
                        egui::ScrollArea::vertical().id_salt("nest1d_results").auto_shrink([false, false]).show(ui, |ui| {
                            if !group.unplaced.is_empty() {
                                ui.label(egui::RichText::new("Unplaced Pieces").strong().color(Color32::from_rgb(235, 95, 85)));
                                for u in &group.unplaced {
                                    ui.label(egui::RichText::new(format!("• {} ({:.1} mm): {}", u.id, u.length_mm, u.reason)).small());
                                }
                                ui.separator();
                            }

                            if !panel.show_all_bars {
                                for pat in &group.patterns {
                                    let title = format!("P{} (×{})  ·  {}", pat.pattern_id, pat.count, pat.summary);
                                    draw_bar_diagram(ui, &pat.sample_bar, &title, panel.use_inches, &tokens);
                                }
                            } else {
                                for (bi, bar) in group.bars.iter().enumerate() {
                                    let title = format!("Bar #{}", bi + 1);
                                    draw_bar_diagram(ui, bar, &title, panel.use_inches, &tokens);
                                }
                            }
                        });
                    }
                });
        });

    panel.open = open;
    if panel.open {
        app.nest_1d_panel = Some(panel);
    }

    if import_csv_now {
        app.pick_open_many_for(&["csv", "txt"], move |app, paths| {
            let Some(path) = paths.first() else { return };
            let read_res = std::fs::read_to_string(path);
            if let Some(p) = app.nest_1d_panel.as_mut() {
                match read_res {
                    Ok(text) => {
                        let parsed = parse_csv_pieces(&text);
                        let n = parsed.len();
                        p.pieces.extend(parsed);
                        p.status = Some(format!("Imported {n} piece row(s) from `{path}`."));
                        p.error = None;
                    }
                    Err(e) => p.error = Some(format!("Could not read CSV: {e}")),
                }
            }
        });
    }

    if export_csv_now {
        app.pick_save("cut-list-1d.csv", &["csv"], move |app, path| {
            let Some(path) = path else { return };
            let Some(p) = app.nest_1d_panel.as_ref() else { return };
            let Some(res) = p.last_result.as_ref() else { return };
            let write_res = export_csv(p, res).and_then(|csv| std::fs::write(&path, csv).map_err(|e| e.to_string()));
            if let Some(p) = app.nest_1d_panel.as_mut() {
                match write_res {
                    Ok(()) => {
                        p.error = None;
                        p.status = Some(format!("Exported CSV to `{path}`."));
                    }
                    Err(e) => p.error = Some(format!("CSV export failed: {e}")),
                }
            }
        });
    }

    if export_pdf_now {
        app.pick_save("nesting-1d-report.pdf", &["pdf"], move |app, path| {
            let Some(path) = path else { return };
            let Some(p) = app.nest_1d_panel.as_ref() else { return };
            let Some(res) = p.last_result.as_ref() else { return };
            let bytes = build_pdf_report(p, res);
            let write_res = std::fs::write(&path, bytes).map_err(|e| e.to_string());
            if let Some(p) = app.nest_1d_panel.as_mut() {
                match write_res {
                    Ok(()) => {
                        p.error = None;
                        p.status = Some(format!("Exported PDF report to `{path}`."));
                    }
                    Err(e) => p.error = Some(format!("PDF export failed: {e}")),
                }
            }
        });
    }
}
