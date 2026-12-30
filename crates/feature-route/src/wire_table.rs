//! Wire gauges, insulation outer diameters, bend limits, ampacity, IEC 60757 colours and masses, and
//! the wire a harness needs added up by what to buy.

use std::collections::BTreeMap;

use cad_geom::det::DetMath;

/// Wire conductor gauge in either American Wire Gauge (AWG) or metric cross-section (mm²).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WireGauge {
    /// American Wire Gauge (0..=36; smaller numbers are thicker).
    Awg(u8),
    /// Metric conductor cross-section in square millimetres.
    Mm2(f64),
}

impl Default for WireGauge {
    fn default() -> Self {
        Self::Awg(22)
    }
}

impl WireGauge {
    /// Parse strings like `"12 AWG"`, `"22awg"`, `"0.5 mm2"`, `"1.5 mm²"`, `"18"`.
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        if s.is_empty() {
            return None;
        }
        let lower = s.to_ascii_lowercase();
        if let Some(num) = lower.strip_suffix("awg").map(str::trim) {
            let awg = num.parse::<u8>().ok()?;
            return (awg <= 36).then_some(Self::Awg(awg));
        }
        if let Some(num) = lower.strip_suffix("mm2").or_else(|| lower.strip_suffix("mm²")).or_else(|| lower.strip_suffix("mm^2")).map(str::trim) {
            let mm2 = num.parse::<f64>().ok()?;
            return (mm2.is_finite() && mm2 > 0.0 && mm2 <= 250.0).then_some(Self::Mm2(mm2));
        }
        // Bare integer defaults to AWG if in typical wire range.
        if let Ok(awg) = lower.parse::<u8>()
            && awg <= 36
        {
            return Some(Self::Awg(awg));
        }
        None
    }

    /// Approximate conductor cross-sectional area in mm².
    pub fn area_mm2(self) -> f64 {
        match self {
            Self::Awg(awg) => {
                if let Some(row) = lookup_awg(awg) {
                    row.area_mm2
                } else {
                    // Exact ASTM B258 formula: d(mm) = 0.127 * 92^((36 - n)/39)
                    let d = 0.127 * 92.0_f64.det_powf((36.0 - f64::from(awg)) / 39.0);
                    std::f64::consts::FRAC_PI_4 * d * d
                }
            }
            Self::Mm2(a) => a.max(0.01),
        }
    }

    /// Nearest standard AWG number for table lookup.
    pub fn nearest_awg(self) -> u8 {
        match self {
            Self::Awg(a) => a.min(36),
            Self::Mm2(area) => {
                let mut best_awg = 22_u8;
                let mut best_err = f64::INFINITY;
                for row in AWG_TABLE {
                    let err = (row.area_mm2 - area).abs();
                    if err < best_err {
                        best_err = err;
                        best_awg = row.awg;
                    }
                }
                best_awg
            }
        }
    }

    /// Human-readable label, e.g. `"12 AWG"` or `"0.75 mm²"`.
    pub fn display_label(self) -> String {
        match self {
            Self::Awg(a) => format!("{a} AWG"),
            Self::Mm2(m) => format!("{m:.2} mm²"),
        }
    }

    /// The gauge as text that [`WireGauge::parse`] reads back as the very same gauge.
    pub fn exact_label(self) -> String {
        match self {
            Self::Awg(_) => self.display_label(),
            Self::Mm2(m) => format!("{m} mm²"),
        }
    }
}

/// Insulation / cable jacket construction class used to estimate wire OD and bend limits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum InsulationType {
    /// High-flex silicone rubber (UL3135 / UL3239).
    #[default]
    Silicone,
    /// Thin-wall PTFE / ETFE fluoropolymer (M22759 / UL1332).
    Ptfe,
    /// Standard hookup PVC (UL1007 / UL1569).
    Ul1007Pvc,
    /// Thin-wall hookup PVC (UL1061).
    Ul1061Pvc,
    /// Automotive cross-linked polyethylene (TXL).
    Txl,
    /// Slim Cat6A shielded twisted-pair cable.
    Cat6A,
    /// LMR-100 / RG-174 coaxial cable.
    Coax,
    /// Generic PVC/XLPE jacket.
    Generic,
}

impl InsulationType {
    /// Infer insulation family from free-form WireViz cable `type` text.
    pub fn infer_from_description(desc: &str) -> Self {
        let low = desc.to_ascii_lowercase();
        if low.contains("cat6") || low.contains("cat5") || low.contains("ethernet") || low.contains("poe") {
            Self::Cat6A
        } else if low.contains("coax") || low.contains("lmr") || low.contains("rg174") || low.contains("sma") {
            Self::Coax
        } else if low.contains("ptfe") || low.contains("teflon") || low.contains("etfe") || low.contains("tefzel") {
            Self::Ptfe
        } else if low.contains("txl") {
            Self::Txl
        } else if low.contains("ul1061") {
            Self::Ul1061Pvc
        } else if low.contains("ul1007") || low.contains("pvc") {
            Self::Ul1007Pvc
        } else if low.contains("silicone") || low.contains("flex") || low.contains("strand") {
            Self::Silicone
        } else {
            Self::Generic
        }
    }

    /// The least bend radius of a wire that is bent once and left, in outer diameters.
    pub const fn min_bend_factor(self) -> f64 {
        match self {
            Self::Silicone => 3.0,
            Self::Ul1007Pvc | Self::Ul1061Pvc | Self::Txl | Self::Cat6A | Self::Generic => 4.0,
            Self::Ptfe | Self::Coax => 5.0,
        }
    }

    /// Suggested UL style callout for factory RFQ packets.
    pub const fn recommended_ul_style(self) -> &'static str {
        match self {
            Self::Silicone => "UL3135 (200°C Silicone)",
            Self::Ptfe => "UL1332 / M22759 (PTFE)",
            Self::Ul1007Pvc => "UL1007 (80°C 300V PVC)",
            Self::Ul1061Pvc => "UL1061 (80°C Thin PVC)",
            Self::Txl => "SAE J1128 TXL (125°C XLPE)",
            Self::Cat6A => "Cat6A S/FTP Slim Patch",
            Self::Coax => "LMR-100 / RG-174 50Ω Coax",
            Self::Generic => "UL1007 / UL3135",
        }
    }
}

/// One row of the standard AWG wire table.
#[derive(Clone, Copy, Debug)]
pub struct WireRow {
    /// AWG number.
    pub awg: u8,
    /// Conductor area (mm²).
    pub area_mm2: f64,
    /// Bare stranded conductor diameter (mm).
    pub conductor_od_mm: f64,
    /// Nominal silicone jacket OD (mm, UL3135-style high-flex).
    pub silicone_od_mm: f64,
    /// Nominal PTFE thin-wall jacket OD (mm).
    pub ptfe_od_mm: f64,
    /// Nominal UL1007 PVC jacket OD (mm).
    pub pvc_od_mm: f64,
    /// Chassis-wiring continuous ampacity (A, conservative enclosed bundle rating).
    pub ampacity_a: f64,
    /// Nominal strip length for standard crimp terminals (mm).
    pub strip_length_mm: f64,
}

/// Standard AWG table (slices — never fixed-length arrays > 10 lines).
pub const AWG_TABLE: &[WireRow] = &[
    WireRow {
        awg: 0,
        area_mm2: 53.49,
        conductor_od_mm: 9.35,
        silicone_od_mm: 13.50,
        ptfe_od_mm: 11.20,
        pvc_od_mm: 12.60,
        ampacity_a: 150.0,
        strip_length_mm: 18.0,
    },
    WireRow {
        awg: 2,
        area_mm2: 33.62,
        conductor_od_mm: 7.42,
        silicone_od_mm: 11.20,
        ptfe_od_mm: 9.20,
        pvc_od_mm: 10.50,
        ampacity_a: 115.0,
        strip_length_mm: 16.0,
    },
    WireRow {
        awg: 4,
        area_mm2: 21.15,
        conductor_od_mm: 5.89,
        silicone_od_mm: 9.20,
        ptfe_od_mm: 7.60,
        pvc_od_mm: 8.60,
        ampacity_a: 85.0,
        strip_length_mm: 14.0,
    },
    WireRow {
        awg: 6,
        area_mm2: 13.30,
        conductor_od_mm: 4.67,
        silicone_od_mm: 7.80,
        ptfe_od_mm: 6.10,
        pvc_od_mm: 7.00,
        ampacity_a: 65.0,
        strip_length_mm: 12.0,
    },
    WireRow {
        awg: 8,
        area_mm2: 8.37,
        conductor_od_mm: 3.71,
        silicone_od_mm: 6.00,
        ptfe_od_mm: 4.80,
        pvc_od_mm: 5.50,
        ampacity_a: 50.0,
        strip_length_mm: 11.0,
    },
    WireRow {
        awg: 10,
        area_mm2: 5.26,
        conductor_od_mm: 2.95,
        silicone_od_mm: 5.20,
        ptfe_od_mm: 3.90,
        pvc_od_mm: 4.50,
        ampacity_a: 35.0,
        strip_length_mm: 10.0,
    },
    WireRow {
        awg: 12,
        area_mm2: 3.31,
        conductor_od_mm: 2.34,
        silicone_od_mm: 4.30,
        ptfe_od_mm: 3.15,
        pvc_od_mm: 3.60,
        ampacity_a: 25.0,
        strip_length_mm: 8.5,
    },
    WireRow {
        awg: 14,
        area_mm2: 2.08,
        conductor_od_mm: 1.85,
        silicone_od_mm: 3.50,
        ptfe_od_mm: 2.55,
        pvc_od_mm: 2.95,
        ampacity_a: 18.0,
        strip_length_mm: 7.0,
    },
    WireRow {
        awg: 16,
        area_mm2: 1.31,
        conductor_od_mm: 1.47,
        silicone_od_mm: 2.90,
        ptfe_od_mm: 2.05,
        pvc_od_mm: 2.40,
        ampacity_a: 13.0,
        strip_length_mm: 5.5,
    },
    WireRow {
        awg: 18,
        area_mm2: 0.823,
        conductor_od_mm: 1.17,
        silicone_od_mm: 2.30,
        ptfe_od_mm: 1.65,
        pvc_od_mm: 1.95,
        ampacity_a: 10.0,
        strip_length_mm: 4.5,
    },
    WireRow {
        awg: 20,
        area_mm2: 0.518,
        conductor_od_mm: 0.93,
        silicone_od_mm: 1.80,
        ptfe_od_mm: 1.35,
        pvc_od_mm: 1.65,
        ampacity_a: 7.5,
        strip_length_mm: 3.5,
    },
    WireRow {
        awg: 22,
        area_mm2: 0.326,
        conductor_od_mm: 0.74,
        silicone_od_mm: 1.65,
        ptfe_od_mm: 1.15,
        pvc_od_mm: 1.50,
        ampacity_a: 5.0,
        strip_length_mm: 3.2,
    },
    WireRow {
        awg: 24,
        area_mm2: 0.205,
        conductor_od_mm: 0.58,
        silicone_od_mm: 1.50,
        ptfe_od_mm: 1.00,
        pvc_od_mm: 1.35,
        ampacity_a: 3.5,
        strip_length_mm: 3.0,
    },
    WireRow {
        awg: 26,
        area_mm2: 0.129,
        conductor_od_mm: 0.46,
        silicone_od_mm: 1.35,
        ptfe_od_mm: 0.88,
        pvc_od_mm: 1.20,
        ampacity_a: 2.2,
        strip_length_mm: 2.8,
    },
    WireRow {
        awg: 28,
        area_mm2: 0.081,
        conductor_od_mm: 0.37,
        silicone_od_mm: 1.20,
        ptfe_od_mm: 0.78,
        pvc_od_mm: 1.05,
        ampacity_a: 1.4,
        strip_length_mm: 2.5,
    },
    WireRow {
        awg: 30,
        area_mm2: 0.051,
        conductor_od_mm: 0.29,
        silicone_od_mm: 0.85,
        ptfe_od_mm: 0.65,
        pvc_od_mm: 0.85,
        ampacity_a: 0.85,
        strip_length_mm: 2.2,
    },
    WireRow {
        awg: 32,
        area_mm2: 0.032,
        conductor_od_mm: 0.23,
        silicone_od_mm: 0.72,
        ptfe_od_mm: 0.55,
        pvc_od_mm: 0.72,
        ampacity_a: 0.50,
        strip_length_mm: 2.0,
    },
    WireRow {
        awg: 34,
        area_mm2: 0.0201,
        conductor_od_mm: 0.18,
        silicone_od_mm: 0.62,
        ptfe_od_mm: 0.46,
        pvc_od_mm: 0.62,
        ampacity_a: 0.30,
        strip_length_mm: 1.8,
    },
    WireRow {
        awg: 36,
        area_mm2: 0.012_668,
        conductor_od_mm: 0.14,
        silicone_od_mm: 0.54,
        ptfe_od_mm: 0.40,
        pvc_od_mm: 0.54,
        ampacity_a: 0.20,
        strip_length_mm: 1.5,
    },
];

/// Look up an exact AWG row if present.
pub fn lookup_awg(awg: u8) -> Option<&'static WireRow> {
    AWG_TABLE.iter().find(|r| r.awg == awg)
}

/// Interpolated or exact AWG row (maps odd AWGs cleanly between neighbours).
fn row_for_gauge(gauge: WireGauge) -> WireRow {
    let awg = gauge.nearest_awg();
    if let Some(exact) = lookup_awg(awg) {
        return *exact;
    }
    // Interpolate between adjacent even AWGs.
    let lo = AWG_TABLE.iter().rev().find(|r| r.awg < awg).copied();
    let hi = AWG_TABLE.iter().find(|r| r.awg > awg).copied();
    match (lo, hi) {
        (Some(a), Some(b)) => {
            let t = f64::from(awg - a.awg) / f64::from(b.awg - a.awg);
            let lerp = |u: f64, v: f64| u + (v - u) * t;
            WireRow {
                awg,
                area_mm2: lerp(a.area_mm2, b.area_mm2),
                conductor_od_mm: lerp(a.conductor_od_mm, b.conductor_od_mm),
                silicone_od_mm: lerp(a.silicone_od_mm, b.silicone_od_mm),
                ptfe_od_mm: lerp(a.ptfe_od_mm, b.ptfe_od_mm),
                pvc_od_mm: lerp(a.pvc_od_mm, b.pvc_od_mm),
                ampacity_a: lerp(a.ampacity_a, b.ampacity_a),
                strip_length_mm: lerp(a.strip_length_mm, b.strip_length_mm),
            }
        }
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => WireRow {
            awg: 22,
            area_mm2: 0.326,
            conductor_od_mm: 0.74,
            silicone_od_mm: 1.65,
            ptfe_od_mm: 1.15,
            pvc_od_mm: 1.50,
            ampacity_a: 5.0,
            strip_length_mm: 3.2,
        },
    }
}

/// Insulated outer diameter of one conductor (mm).
pub fn jacket_od_mm(gauge: WireGauge, insulation: InsulationType) -> f64 {
    let row = row_for_gauge(gauge);
    match insulation {
        InsulationType::Silicone => row.silicone_od_mm,
        InsulationType::Ptfe => row.ptfe_od_mm,
        InsulationType::Ul1007Pvc | InsulationType::Generic => row.pvc_od_mm,
        InsulationType::Ul1061Pvc => (row.pvc_od_mm * 0.85).max(row.conductor_od_mm + 0.35),
        InsulationType::Txl => (row.pvc_od_mm * 0.92).max(row.conductor_od_mm + 0.45),
        InsulationType::Cat6A => 4.2,
        InsulationType::Coax => 2.8,
    }
}

/// Conservative enclosed-bundle continuous ampacity (A).
pub fn ampacity_a(gauge: WireGauge) -> f64 {
    row_for_gauge(gauge).ampacity_a
}

/// Recommended crimp strip length (mm).
pub fn strip_length_mm(gauge: WireGauge) -> f64 {
    row_for_gauge(gauge).strip_length_mm
}

/// Copper mass per metre of one conductor (g/m), using Cu density 8.96 g/cm³.
pub fn copper_mass_g_per_m(gauge: WireGauge) -> f64 {
    // 1 mm² × 1 m = 1 cm³ => 8.96 g/m per mm²
    gauge.area_mm2() * 8.96
}

/// Total wire mass per metre including insulation jacket (g/m).
pub fn wire_mass_g_per_m(gauge: WireGauge, insulation: InsulationType, od_override_mm: Option<f64>) -> f64 {
    let cu_area = gauge.area_mm2();
    let od = od_override_mm.filter(|d| d.is_finite() && *d > 0.0).unwrap_or_else(|| jacket_od_mm(gauge, insulation));
    let total_area = std::f64::consts::FRAC_PI_4 * od * od;
    let ins_area = (total_area - cu_area).max(0.0);
    let ins_density = match insulation {
        InsulationType::Ptfe => 2.15,
        InsulationType::Silicone => 1.20,
        InsulationType::Txl => 0.95,
        _ => 1.38,
    };
    cu_area * 8.96 + ins_area * ins_density
}

/// The least radius a single wire of this outer diameter is bent to, for its centreline (mm).
///
/// A wire that flexes in use gets twice the radius of one that is bent once and left.
pub fn min_bend_radius_mm(od_mm: f64, insulation: InsulationType, dynamic: bool) -> f64 {
    let od = if od_mm.is_finite() { od_mm.max(0.0) } else { 0.0 };
    let fixed = insulation.min_bend_factor() * od;
    if dynamic { 2.0 * fixed } else { fixed }
}

/// A length of one wire to be cut.
#[derive(Clone, Debug, PartialEq)]
pub struct CutWire {
    /// Conductor gauge.
    pub gauge: WireGauge,
    /// Insulation class.
    pub insulation: InsulationType,
    /// IEC 60757 colour code.
    pub color: String,
    /// The length it is cut to (mm).
    pub cut_length_mm: f64,
}

/// The wire to buy of one gauge, colour and style.
#[derive(Clone, Debug, PartialEq)]
pub struct WireSpoolRow {
    /// Wire gauge label.
    pub gauge: String,
    /// Colour code.
    pub color: String,
    /// The colour's name.
    pub color_name: String,
    /// UL style.
    pub ul_style: String,
    /// How many wires are cut from it.
    pub wire_count: usize,
    /// The sum of their cut lengths (mm).
    pub total_cut_length_mm: f64,
    /// That with a tenth more for setup, rounded up to 0.1 m.
    pub purchase_length_m: f64,
}

/// Cut wires added up by gauge (thickest first), colour and style.
pub fn wire_spools(wires: &[CutWire]) -> Vec<WireSpoolRow> {
    let mut rows: BTreeMap<(u64, String, &str), WireSpoolRow> = BTreeMap::new();
    for w in wires {
        let ul_style = w.insulation.recommended_ul_style();
        let color = w.color.trim().to_ascii_uppercase();
        // Areas are positive, so their bits sort as they do.
        let thickest_first = !w.gauge.area_mm2().to_bits();
        let row = rows.entry((thickest_first, color.clone(), ul_style)).or_insert_with(|| WireSpoolRow {
            gauge: w.gauge.display_label(),
            color_name: format_color_name(&color),
            color,
            ul_style: ul_style.to_string(),
            wire_count: 0,
            total_cut_length_mm: 0.0,
            purchase_length_m: 0.0,
        });
        row.wire_count += 1;
        row.total_cut_length_mm += w.cut_length_mm;
    }
    let mut rows: Vec<WireSpoolRow> = rows.into_values().collect();
    for row in &mut rows {
        row.purchase_length_m = (row.total_cut_length_mm * 1.10 / 100.0 - 1e-9).ceil().max(0.0) / 10.0;
    }
    rows
}

/// IEC 60757 color entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WireColorInfo {
    /// Two-letter IEC 60757 code (e.g. `"RD"`).
    pub code: &'static str,
    /// Human-readable color name (e.g. `"Red"`).
    pub name: &'static str,
    /// Display sRGB triple.
    pub rgb: [u8; 3],
}

/// IEC 60757 wire color table.
pub const IEC_COLORS: &[WireColorInfo] = &[
    WireColorInfo { code: "BK", name: "Black", rgb: [30, 30, 35] },
    WireColorInfo { code: "BN", name: "Brown", rgb: [139, 69, 19] },
    WireColorInfo { code: "RD", name: "Red", rgb: [215, 38, 38] },
    WireColorInfo { code: "OG", name: "Orange", rgb: [235, 118, 20] },
    WireColorInfo { code: "YE", name: "Yellow", rgb: [230, 198, 25] },
    WireColorInfo { code: "GN", name: "Green", rgb: [34, 150, 56] },
    WireColorInfo { code: "BU", name: "Blue", rgb: [35, 102, 210] },
    WireColorInfo { code: "VT", name: "Violet", rgb: [135, 65, 190] },
    WireColorInfo { code: "GY", name: "Grey", rgb: [130, 136, 145] },
    WireColorInfo { code: "WH", name: "White", rgb: [242, 244, 248] },
    WireColorInfo { code: "PK", name: "Pink", rgb: [232, 128, 172] },
    WireColorInfo { code: "TQ", name: "Turquoise", rgb: [28, 178, 178] },
    WireColorInfo { code: "GD", name: "Gold", rgb: [204, 165, 45] },
    WireColorInfo { code: "SR", name: "Silver", rgb: [185, 192, 200] },
];

/// Resolve an IEC 60757 two-letter wire color code (supports dual-color `"RDWH"` via base color).
pub fn color_info(code: &str) -> Option<&'static WireColorInfo> {
    let trimmed = code.trim();
    let upper = trimmed.to_ascii_uppercase();
    let primary = upper.split(':').next().unwrap_or(upper.as_str());
    let base = primary.get(..2).unwrap_or(primary);
    IEC_COLORS.iter().find(|c| c.code == base)
}

/// Human-friendly wire color description (e.g. `"RD"` -> `"Red (RD)"`).
pub fn format_color_name(code: &str) -> String {
    match color_info(code) {
        Some(info) => format!("{} ({})", info.name, code.trim().to_ascii_uppercase()),
        None if code.trim().is_empty() => "Unassigned".to_string(),
        None => code.trim().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_awg_and_metric_gauges() {
        assert_eq!(WireGauge::parse("12 AWG"), Some(WireGauge::Awg(12)));
        assert_eq!(WireGauge::parse("22awg"), Some(WireGauge::Awg(22)));
        assert_eq!(WireGauge::parse("0.75 mm2"), Some(WireGauge::Mm2(0.75)));
        assert_eq!(WireGauge::parse("1.5 mm²"), Some(WireGauge::Mm2(1.5)));
        assert_eq!(WireGauge::parse("bad"), None);
        for mm2 in [0.004, 0.125, 0.75, 1.0 / 3.0] {
            assert_eq!(WireGauge::parse(&WireGauge::Mm2(mm2).exact_label()), Some(WireGauge::Mm2(mm2)));
        }
        assert_eq!(WireGauge::parse(&WireGauge::Awg(33).exact_label()), Some(WireGauge::Awg(33)));
    }

    #[test]
    fn silicone_od_monotonic_with_gauge() {
        let od8 = jacket_od_mm(WireGauge::Awg(8), InsulationType::Silicone);
        let od12 = jacket_od_mm(WireGauge::Awg(12), InsulationType::Silicone);
        let od22 = jacket_od_mm(WireGauge::Awg(22), InsulationType::Silicone);
        assert!(od8 > od12 && od12 > od22);
    }

    #[test]
    fn iec_color_lookup() {
        assert_eq!(color_info("rd").map(|c| c.name), Some("Red"));
        assert_eq!(color_info("TQ").map(|c| c.name), Some("Turquoise"));
    }

    #[test]
    fn a_colour_that_is_not_one_is_no_panic() {
        assert_eq!(color_info("é"), None);
        assert_eq!(color_info("ré:x"), None);
        assert_eq!(color_info("RDWH").map(|c| c.code), Some("RD"));
        assert_eq!(format_color_name(" "), "Unassigned");
    }

    #[test]
    fn a_gauge_between_or_past_the_rows_follows_them() {
        let area = |g: u8| WireGauge::Awg(g).area_mm2();
        for g in 1..=36 {
            assert!(area(g) < area(g - 1), "{g}");
        }
        assert!((area(36) - 0.012_668).abs() < 1e-5);
        assert_eq!(WireGauge::Mm2(0.5).nearest_awg(), 20);
        let between = ampacity_a(WireGauge::Awg(13));
        assert!((between - 21.5).abs() < 1e-9);
        // The finest gauges are their own, not the 32 AWG row's.
        for g in 33..=36 {
            let (this, thicker) = (WireGauge::Awg(g), WireGauge::Awg(g - 1));
            assert_eq!(this.nearest_awg(), g);
            assert!(ampacity_a(this) < ampacity_a(thicker), "{g}");
            assert!(jacket_od_mm(this, InsulationType::Ptfe) < jacket_od_mm(thicker, InsulationType::Ptfe), "{g}");
        }
        assert_eq!(WireGauge::Mm2(0.0127).nearest_awg(), 36);
    }

    #[test]
    fn a_wire_that_flexes_bends_wider() {
        assert_eq!(min_bend_radius_mm(2.0, InsulationType::Silicone, false), 6.0);
        assert_eq!(min_bend_radius_mm(2.0, InsulationType::Ptfe, true), 20.0);
        assert_eq!(min_bend_radius_mm(f64::NAN, InsulationType::Ptfe, true), 0.0);
    }

    #[test]
    fn wire_to_buy_is_added_up_by_kind() {
        let wire = |awg, color: &str, cut_length_mm| CutWire {
            gauge: WireGauge::Awg(awg),
            insulation: InsulationType::Silicone,
            color: color.into(),
            cut_length_mm,
        };
        let rows = wire_spools(&[wire(22, "RD", 400.0), wire(8, "BK", 1000.0), wire(22, "rd", 600.0)]);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].gauge.as_str(), rows[0].wire_count), ("8 AWG", 1));
        assert_eq!((rows[1].wire_count, rows[1].total_cut_length_mm), (2, 1000.0));
        assert_eq!(rows[1].purchase_length_m, 1.1);
    }
}
