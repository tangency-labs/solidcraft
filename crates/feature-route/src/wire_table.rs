//! Wire gauges, insulated outer diameters, bend limits and IEC 60757 colours.

/// The thickest metric conductor (mm²): a little over 0 AWG, the thickest the table knows.
const MAX_MM2: f64 = 60.0;

/// The size of a wire's conductor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WireGauge {
    /// American Wire Gauge, 0 to 36; smaller numbers are thicker.
    Awg(u8),
    /// A cross-section in square millimetres.
    Mm2(f64),
}

impl Default for WireGauge {
    fn default() -> Self {
        Self::Awg(22)
    }
}

impl WireGauge {
    /// Reads `"12 AWG"`, `"22awg"`, `"18"`, `"0.5 mm2"`, `"1.5 mm²"` and the like. `None` for
    /// anything else, an AWG past 36, or a cross-section that is not above 0 and up to 60 mm².
    pub fn parse(raw: &str) -> Option<Self> {
        let text = raw.trim().to_ascii_lowercase();
        if let Some(number) = ["mm2", "mm²", "mm^2"].iter().find_map(|unit| text.strip_suffix(unit)) {
            let mm2 = number.trim().parse::<f64>().ok()?;
            return (mm2 > 0.0 && mm2 <= MAX_MM2).then_some(Self::Mm2(mm2));
        }
        let number = text.strip_suffix("awg").unwrap_or(&text);
        let awg = number.trim().parse::<u8>().ok()?;
        (awg <= 36).then_some(Self::Awg(awg))
    }

    /// The gauge as text that [`WireGauge::parse`] reads back as the very same gauge.
    pub fn exact_label(self) -> String {
        match self {
            Self::Awg(awg) => format!("{awg} AWG"),
            Self::Mm2(mm2) => format!("{mm2} mm²"),
        }
    }
}

/// What a wire is insulated with: it sets the usual outer diameter and how tightly it bends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InsulationType {
    /// High-flex silicone rubber (UL3135, UL3239).
    Silicone,
    /// Thin-wall PTFE or ETFE (M22759, UL1332).
    Ptfe,
    /// Thin-wall hookup PVC (UL1061).
    ThinPvc,
    /// Automotive cross-linked polyethylene (TXL).
    Txl,
    /// Slim shielded twisted-pair data cable.
    Cat6A,
    /// Thin 50 Ω coaxial cable (LMR-100, RG-174).
    Coax,
    /// Hookup PVC (UL1007), and anything not known.
    #[default]
    Pvc,
}

impl InsulationType {
    /// The insulation a description such as `"UL1061"` or `"Silicone, high flex"` names.
    pub fn infer_from_description(description: &str) -> Self {
        let low = description.to_ascii_lowercase();
        let says = |words: &[&str]| words.iter().any(|word| low.contains(word));
        if says(&["cat6", "cat5", "ethernet"]) {
            Self::Cat6A
        } else if says(&["coax", "lmr", "rg174", "rg-174"]) {
            Self::Coax
        } else if says(&["ptfe", "teflon", "etfe", "tefzel"]) {
            Self::Ptfe
        } else if says(&["txl"]) {
            Self::Txl
        } else if says(&["ul1061"]) {
            Self::ThinPvc
        } else if says(&["silicone"]) {
            Self::Silicone
        } else {
            Self::Pvc
        }
    }

    /// The least bend radius of a wire that is bent once and left, in outer diameters.
    const fn min_bend_factor(self) -> f64 {
        match self {
            Self::Silicone => 3.0,
            Self::Pvc | Self::ThinPvc | Self::Txl | Self::Cat6A => 4.0,
            Self::Ptfe | Self::Coax => 5.0,
        }
    }
}

/// A gauge's row: its number, cross-section (mm²), and the usual diameters (mm) of the stranded
/// conductor and of the wire in silicone, in thin-wall PTFE and in hookup PVC.
type Row = (u8, f64, f64, f64, f64, f64);

/// The even gauges; an odd one lies halfway between its neighbours.
const AWG_TABLE: &[Row] = &[
    (0, 53.49, 9.35, 13.50, 11.20, 12.60),
    (2, 33.62, 7.42, 11.20, 9.20, 10.50),
    (4, 21.15, 5.89, 9.20, 7.60, 8.60),
    (6, 13.30, 4.67, 7.80, 6.10, 7.00),
    (8, 8.37, 3.71, 6.00, 4.80, 5.50),
    (10, 5.26, 2.95, 5.20, 3.90, 4.50),
    (12, 3.31, 2.34, 4.30, 3.15, 3.60),
    (14, 2.08, 1.85, 3.50, 2.55, 2.95),
    (16, 1.31, 1.47, 2.90, 2.05, 2.40),
    (18, 0.823, 1.17, 2.30, 1.65, 1.95),
    (20, 0.518, 0.93, 1.80, 1.35, 1.65),
    (22, 0.326, 0.74, 1.65, 1.15, 1.50),
    (24, 0.205, 0.58, 1.50, 1.00, 1.35),
    (26, 0.129, 0.46, 1.35, 0.88, 1.20),
    (28, 0.081, 0.37, 1.20, 0.78, 1.05),
    (30, 0.051, 0.29, 0.85, 0.65, 0.85),
    (32, 0.032, 0.23, 0.72, 0.55, 0.72),
    (34, 0.0201, 0.18, 0.62, 0.46, 0.62),
    (36, 0.0127, 0.14, 0.54, 0.40, 0.54),
];

/// The usual outer diameter of a wire (mm). A metric conductor has its nearest even AWG's.
pub fn jacket_od_mm(gauge: WireGauge, insulation: InsulationType) -> f64 {
    let od = |(_, _, conductor, silicone, ptfe, pvc): &Row| match insulation {
        InsulationType::Silicone => *silicone,
        InsulationType::Ptfe => *ptfe,
        InsulationType::Pvc => *pvc,
        InsulationType::ThinPvc => (pvc * 0.85).max(conductor + 0.35),
        InsulationType::Txl => (pvc * 0.92).max(conductor + 0.45),
        InsulationType::Cat6A => 4.2,
        InsulationType::Coax => 2.8,
    };
    match gauge {
        WireGauge::Awg(awg) => {
            let thicker = AWG_TABLE.iter().rev().find(|row| row.0 <= awg).map(od);
            let thinner = AWG_TABLE.iter().find(|row| row.0 >= awg).map(od);
            let (a, b) = (thicker.or(thinner), thinner.or(thicker));
            0.5 * (a.unwrap_or_default() + b.unwrap_or_default())
        }
        WireGauge::Mm2(mm2) => {
            let nearest = AWG_TABLE.iter().min_by(|a, b| (a.1 - mm2).abs().total_cmp(&(b.1 - mm2).abs()));
            nearest.map(od).unwrap_or_default()
        }
    }
}

/// The least radius a wire of this outer diameter is bent to, for its centreline (mm).
pub fn min_bend_radius_mm(od_mm: f64, insulation: InsulationType) -> f64 {
    insulation.min_bend_factor() * od_mm
}

/// A wire colour: its IEC 60757 code, its name and how it is drawn (sRGB).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WireColor {
    /// The two-letter code.
    pub code: &'static str,
    /// Its name.
    pub name: &'static str,
    /// The sRGB it is drawn in.
    pub rgb: [u8; 3],
}

const IEC_COLORS: &[WireColor] = &[
    WireColor { code: "BK", name: "Black", rgb: [30, 30, 35] },
    WireColor { code: "BN", name: "Brown", rgb: [139, 69, 19] },
    WireColor { code: "RD", name: "Red", rgb: [215, 38, 38] },
    WireColor { code: "OG", name: "Orange", rgb: [235, 118, 20] },
    WireColor { code: "YE", name: "Yellow", rgb: [230, 198, 25] },
    WireColor { code: "GN", name: "Green", rgb: [34, 150, 56] },
    WireColor { code: "BU", name: "Blue", rgb: [35, 102, 210] },
    WireColor { code: "VT", name: "Violet", rgb: [135, 65, 190] },
    WireColor { code: "GY", name: "Grey", rgb: [130, 136, 145] },
    WireColor { code: "WH", name: "White", rgb: [242, 244, 248] },
    WireColor { code: "PK", name: "Pink", rgb: [232, 128, 172] },
    WireColor { code: "TQ", name: "Turquoise", rgb: [28, 178, 178] },
    WireColor { code: "GD", name: "Gold", rgb: [204, 165, 45] },
    WireColor { code: "SR", name: "Silver", rgb: [185, 192, 200] },
];

/// The colour an IEC 60757 code names, in either case. A two-colour code such as `"RDWH"` gives
/// its first.
pub fn wire_color(code: &str) -> Option<&'static WireColor> {
    let base = code.trim().get(..2)?;
    IEC_COLORS.iter().find(|c| c.code.eq_ignore_ascii_case(base))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gauges_are_read_and_written_back_exactly() {
        assert_eq!(WireGauge::parse("12 AWG"), Some(WireGauge::Awg(12)));
        assert_eq!(WireGauge::parse(" 22awg "), Some(WireGauge::Awg(22)));
        assert_eq!(WireGauge::parse("18"), Some(WireGauge::Awg(18)));
        assert_eq!(WireGauge::parse("0.75 mm2"), Some(WireGauge::Mm2(0.75)));
        assert_eq!(WireGauge::parse("1.5 mm^2"), Some(WireGauge::Mm2(1.5)));
        for bad in ["", "bad", "37 AWG", "-1 AWG", "1.5", "0 mm2", "-1 mm2", "NaN mm2", "inf mm2", "61 mm2", "mm²", "é"] {
            assert_eq!(WireGauge::parse(bad), None, "{bad}");
        }
        for mm2 in [0.004, 0.125, 0.75, 1.0 / 3.0] {
            let gauge = WireGauge::Mm2(mm2);
            assert_eq!(WireGauge::parse(&gauge.exact_label()), Some(gauge));
        }
        for awg in 0..=36 {
            let gauge = WireGauge::Awg(awg);
            assert_eq!(WireGauge::parse(&gauge.exact_label()), Some(gauge));
        }
    }

    #[test]
    fn every_gauge_is_thinner_than_the_one_before() {
        use InsulationType::{Ptfe, Pvc, Silicone, ThinPvc, Txl};
        for insulation in [Silicone, Ptfe, Pvc, ThinPvc, Txl] {
            for awg in 1..=36 {
                let (this, thicker) = (WireGauge::Awg(awg), WireGauge::Awg(awg - 1));
                assert!(jacket_od_mm(this, insulation) < jacket_od_mm(thicker, insulation), "{awg} {insulation:?}");
            }
        }
        assert_eq!(jacket_od_mm(WireGauge::Awg(22), Silicone), 1.65);
        assert!((jacket_od_mm(WireGauge::Awg(33), Ptfe) - 0.505).abs() < 1e-12);
        assert_eq!(jacket_od_mm(WireGauge::Mm2(0.5), Pvc), 1.65);
    }

    #[test]
    fn insulation_is_read_from_its_description() {
        for (text, want) in [
            ("UL3135 silicone", InsulationType::Silicone),
            ("Tefzel", InsulationType::Ptfe),
            ("UL1061", InsulationType::ThinPvc),
            ("TXL", InsulationType::Txl),
            ("Cat6A S/FTP", InsulationType::Cat6A),
            ("RG-174 coax", InsulationType::Coax),
            ("something else", InsulationType::Pvc),
        ] {
            assert_eq!(InsulationType::infer_from_description(text), want, "{text}");
        }
        assert_eq!(min_bend_radius_mm(2.0, InsulationType::Ptfe), 10.0);
    }

    #[test]
    fn colours_are_looked_up_by_code() {
        assert_eq!(wire_color("rd").map(|c| c.name), Some("Red"));
        assert_eq!(wire_color("RDWH").map(|c| c.code), Some("RD"));
        for none in ["", "é", "ré:x", "ZZ", "R"] {
            assert_eq!(wire_color(none), None, "{none}");
        }
    }
}
