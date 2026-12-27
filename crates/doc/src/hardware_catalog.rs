//! Press-in sheet metal hardware: what a sheet needs for a self-clinching nut, flush nut, stud or
//! standoff (#17752). A finite table of metric sizes, in millimetres. Sources, and how a value
//! was chosen where makers differ, are in docs/hardware-catalogue.md. A size's thread is read by
//! the kernel's thread service ([`crate::read_thread`]), as every thread in a design is.

use crate::read_thread;
use crate::thread_forms::ThreadItem;

/// The kinds of press-in hardware, in table order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareKind {
    /// A self-clinching nut: its head stands proud of the sheet on the side it is pressed in from.
    Nut,
    /// A self-clinching nut that ends flush with the sheet on the other side.
    FlushNut,
    /// A self-clinching stud (a threaded pin).
    Stud,
    /// A self-clinching standoff (a threaded spacer, blind or through: the hole is the same).
    /// The part that can be shown is the blind kind.
    Standoff,
}

impl HardwareKind {
    /// The name the commands and the design file use.
    pub fn name(self) -> &'static str {
        match self {
            HardwareKind::Nut => "nut",
            HardwareKind::FlushNut => "flush_nut",
            HardwareKind::Stud => "stud",
            HardwareKind::Standoff => "standoff",
        }
    }

    /// The name for people to read, in messages: `flush nut`.
    pub fn label(self) -> &'static str {
        match self {
            HardwareKind::Nut => "nut",
            HardwareKind::FlushNut => "flush nut",
            HardwareKind::Stud => "stud",
            HardwareKind::Standoff => "standoff",
        }
    }

    pub fn from_name(text: &str) -> Option<Self> {
        [HardwareKind::Nut, HardwareKind::FlushNut, HardwareKind::Stud, HardwareKind::Standoff].into_iter().find(|k| k.name() == text.trim())
    }

    /// Whether the hardware has a length of its own (a stud's or a standoff's); a nut has none.
    pub fn has_length(self) -> bool {
        matches!(self, HardwareKind::Stud | HardwareKind::Standoff)
    }
}

/// How far a mounting hole may be over its size: every maker prints +0.08 / -0.00.
pub const HOLE_TOLERANCE: f64 = 0.08;

/// One size of one kind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HardwareSize {
    pub kind: HardwareKind,
    /// ISO metric coarse designation, as the thread service writes it (`M3`).
    pub thread: &'static str,
    /// The mounting hole's diameter (mm); the hole may be up to [`HOLE_TOLERANCE`] over it.
    pub hole: f64,
    /// The thinnest sheet the hardware is made for (mm).
    pub min_sheet: f64,
    /// The least distance from the hole's centre to a sheet edge (mm). Near a bend it is the
    /// distance to where the flat sheet ends and the bend starts.
    pub edge: f64,
}

impl HardwareSize {
    /// The part's id: `<kind>.<thread>` in lower case, as the design saves it (`nut.m3`).
    pub fn part(&self) -> String {
        format!("{}.{}", self.kind.name().replace('_', "-"), self.thread.to_ascii_lowercase())
    }
}

const fn row(kind: HardwareKind, thread: &'static str, hole: f64, min_sheet: f64, edge: f64) -> HardwareSize {
    HardwareSize { kind, thread, hole, min_sheet, edge }
}

use HardwareKind::{FlushNut, Nut, Standoff, Stud};

/// Sorted by kind, then by size.
const TABLE: &[HardwareSize] = &[
    row(Nut, "M2", 4.25, 0.8, 4.8),
    row(Nut, "M2.5", 4.25, 0.8, 4.8),
    row(Nut, "M3", 4.25, 0.8, 4.8),
    row(Nut, "M4", 5.4, 0.8, 6.9),
    row(Nut, "M5", 6.4, 0.8, 7.1),
    row(Nut, "M6", 8.75, 1.4, 8.6),
    row(Nut, "M8", 10.5, 1.4, 9.7),
    row(FlushNut, "M2.5", 4.4, 1.5, 6.0),
    row(FlushNut, "M3", 4.4, 1.5, 6.0),
    row(FlushNut, "M4", 7.4, 1.5, 7.2),
    row(FlushNut, "M5", 7.92, 1.5, 8.8),
    row(FlushNut, "M6", 8.75, 3.2, 8.8),
    row(Stud, "M3", 3.0, 1.0, 5.6),
    row(Stud, "M4", 4.0, 1.0, 7.2),
    row(Stud, "M5", 5.0, 1.0, 7.2),
    row(Stud, "M6", 6.0, 1.6, 7.9),
    row(Stud, "M8", 8.0, 2.4, 9.6),
    row(Standoff, "M3", 4.2, 1.0, 6.0),
    row(Standoff, "M4", 7.2, 1.3, 8.0),
    row(Standoff, "M5", 7.2, 1.3, 8.0),
];

/// Every size the table has, in table order.
pub fn hardware_sizes() -> &'static [HardwareSize] {
    TABLE
}

/// The sizes of one kind, in table order.
pub fn hardware_sizes_of(kind: HardwareKind) -> Vec<HardwareSize> {
    TABLE.iter().filter(|s| s.kind == kind).copied().collect()
}

/// The row for a kind and a thread written as the thread service reads it (`M3`, `m3`, `M3x0.5`).
/// None: the thread is not an ISO metric coarse size, or the table has no row for it.
pub fn hardware_size(kind: HardwareKind, thread: &str) -> Option<HardwareSize> {
    let read = read_thread(thread).ok().filter(|t| t.series == ThreadItem::IsoMetricCoarse)?;
    TABLE.iter().find(|s| s.kind == kind && s.thread == read.designation).copied()
}

/// The simple exact envelope of one purchased part, in millimetres. The head of a stud or
/// standoff is pressed into sheet material and is omitted: only the material in the mounting
/// hole and outside the sheet is represented. Threads are cosmetic and remove no volume.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HardwareOuter {
    pub shank_diameter: f64,
    pub head_diameter: f64,
    pub head_height: f64,
    /// A nut's shank length, or a stud's/standoff's overall length from the sheet's far face.
    pub depth: f64,
    /// A blind standoff's bore depth from its free end; other kinds have none here.
    pub bore_depth: Option<f64>,
}

// The outer-size table uses the larger of the two printed head diameters/heights (outside
// the sheet), and the smaller shank diameter/depth (inside its hole). Eligibility takes the
// larger minimum sheet thickness. Only codes printed by both sources are used; see
// docs/hardware-catalogue.md for the paired figures and sources.
const SMALL_NUT_SHANKS: &[(f64, f64)] = &[(0.8, 0.77), (1.0, 0.97), (1.4, 1.38)];
const M6_NUT_SHANKS: &[(f64, f64)] = &[(0.92, 0.89), (1.2, 1.15), (1.4, 1.38), (2.3, 2.21)];
const M8_NUT_SHANKS: &[(f64, f64)] = &[(1.4, 1.38), (2.3, 2.21)];
const SMALL_FLUSH_SHANKS: &[(f64, f64)] = &[(1.53, 1.50), (2.32, 2.30)];
const M6_FLUSH_SHANKS: &[(f64, f64)] = &[(3.18, 3.05)];

fn longest_shank(codes: &[(f64, f64)], thickness: f64) -> Option<f64> {
    codes.iter().rev().find(|(from, depth)| thickness >= *from && thickness >= *depth).map(|(_, depth)| *depth)
}

/// Minimum blind thread depth for the next shorter listed overall length. Below 6 mm there
/// is no part; above the longest listed length the last depth still applies.
fn blind_depth(length: f64) -> Option<f64> {
    [(6.0, 3.2), (8.0, 4.0), (10.0, 4.0), (12.0, 5.0), (14.0, 6.5), (16.0, 6.5), (18.0, 9.5), (20.0, 9.5), (22.0, 9.5), (25.0, 9.5)]
        .into_iter()
        .rev()
        .find(|(from, _)| length >= *from)
        .map(|(_, depth)| depth)
}

/// Dimensions for a visible part, independent of the mounting-hole checks. `None` leaves the
/// mounting hole intact: no outer sizes, no permitted shank code, a non-finite input, a stud or
/// standoff not longer than the sheet, or a blind standoff shorter than 6 mm.
pub fn hardware_outer(kind: HardwareKind, thread: &str, thickness: f64, length: Option<f64>) -> Option<HardwareOuter> {
    if !thickness.is_finite() || thickness <= 0.0 {
        return None;
    }
    let size = hardware_size(kind, thread)?;
    let (shank_diameter, head_diameter, head_height, depth, bore_depth) = match kind {
        Nut => {
            let (c, e, t, codes) = match size.thread {
                "M2" | "M2.5" | "M3" => (4.20, 6.35, 1.5, SMALL_NUT_SHANKS),
                "M4" => (5.38, 7.95, 2.0, SMALL_NUT_SHANKS),
                "M5" => (6.33, 8.75, 2.0, SMALL_NUT_SHANKS),
                "M6" => (8.72, 11.10, 4.08, M6_NUT_SHANKS),
                "M8" => (10.47, 12.65, 5.47, M8_NUT_SHANKS),
                _ => return None,
            };
            (c, e, t, longest_shank(codes, thickness)?, None)
        }
        FlushNut => {
            let (c, codes) = match size.thread {
                "M2.5" | "M3" => (4.35, SMALL_FLUSH_SHANKS),
                "M4" => (7.35, SMALL_FLUSH_SHANKS),
                "M5" => (7.90, SMALL_FLUSH_SHANKS),
                "M6" => (8.72, M6_FLUSH_SHANKS),
                _ => return None,
            };
            (c, 0.0, 0.0, longest_shank(codes, thickness)?, None)
        }
        Stud | Standoff => {
            let length = length.filter(|length| length.is_finite() && *length > thickness)?;
            if kind == Stud {
                (read_thread(size.thread).ok()?.major_diameter, 0.0, 0.0, length, None)
            } else {
                let c = match size.thread {
                    "M3" => 4.19,
                    "M4" | "M5" => 7.12,
                    _ => return None,
                };
                (c, 0.0, 0.0, length, Some(blind_depth(length)?))
            }
        }
    };
    Some(HardwareOuter { shank_diameter, head_diameter, head_height, depth, bore_depth })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table's own rules: sorted, no row twice, every number a sane length, the hole no
    /// smaller than the thread's major diameter for a stud (its pin goes through) and the nut
    /// kinds' holes above the thread, the edge distance more than half the hole.
    #[test]
    fn table_is_sorted_and_sane() {
        let t = hardware_sizes();
        assert!(!t.is_empty());
        for w in t.windows(2) {
            let key = |s: &HardwareSize| (s.kind, read_thread(s.thread).map(|p| p.major_diameter).unwrap_or(f64::NAN));
            assert!(key(&w[0]) < key(&w[1]), "{:?} before {:?}", w[0], w[1]);
        }
        for s in t {
            let thread = read_thread(s.thread).unwrap_or_else(|_| panic!("{} is not a thread", s.thread));
            assert_eq!(thread.designation, s.thread);
            assert_eq!(thread.series, ThreadItem::IsoMetricCoarse);
            assert!(s.hole >= thread.major_diameter - 1e-9, "{s:?}");
            assert!(s.min_sheet > 0.0 && s.min_sheet < 10.0, "{s:?}");
            assert!(s.edge > s.hole / 2.0, "{s:?}");
            assert_eq!(hardware_size(s.kind, s.thread), Some(*s));
        }
    }

    #[test]
    fn looks_up_by_kind_and_written_thread() {
        let m3 = hardware_size(HardwareKind::Nut, "m3").unwrap();
        assert_eq!((m3.hole, m3.min_sheet, m3.edge), (4.25, 0.8, 4.8));
        assert_eq!(m3.part(), "nut.m3");
        // An M2 nut has the M3's shank, so the same hole; M2 comes as a nut only.
        let m2 = hardware_size(HardwareKind::Nut, "M2x0.4").unwrap();
        assert_eq!((m2.part().as_str(), m2.hole, m2.min_sheet, m2.edge), ("nut.m2", 4.25, 0.8, 4.8));
        for kind in [HardwareKind::FlushNut, HardwareKind::Stud, HardwareKind::Standoff] {
            assert_eq!(hardware_size(kind, "M2"), None);
        }
        assert_eq!(hardware_size(HardwareKind::FlushNut, "M5").unwrap().part(), "flush-nut.m5");
        // Fine pitch is another size; a thread the kind lacks, or not metric, has no row.
        assert_eq!(hardware_size(HardwareKind::Nut, "M3x0.35"), None);
        assert_eq!(hardware_size(HardwareKind::Standoff, "M6"), None);
        assert_eq!(hardware_size(HardwareKind::Stud, "M2.5"), None);
        assert_eq!(hardware_size(HardwareKind::Nut, "1/4-20 UNC"), None);
        assert_eq!(hardware_size(HardwareKind::Nut, ""), None);
        assert_eq!(HardwareKind::from_name("flush_nut"), Some(HardwareKind::FlushNut));
        assert_eq!(HardwareKind::from_name("hex"), None);
        assert_eq!(hardware_sizes_of(HardwareKind::Stud).len(), 5);
    }

    #[test]
    fn outer_sizes_choose_the_longest_permitted_shank_and_leave_a_thick_sheet_open() {
        // A 1.25 mm sheet admits the 1.0 code (0.97 mm shank), but not 1.4. At 4 mm the
        // longest M3 code is still 1.38: 4 - 1.38 = 2.62 mm of the hole remains unfilled.
        let small = hardware_outer(Nut, "M3", 1.25, None).unwrap();
        assert_eq!((small.shank_diameter, small.head_diameter, small.head_height, small.depth), (4.20, 6.35, 1.5, 0.97));
        assert_eq!(hardware_outer(Nut, "M3", 4.0, None).unwrap().depth, 1.38);
        // M6's two shorter codes are 0.92 (0.89 deep) and 1.2 (1.15 deep); 2.3 gives 2.21.
        for (gauge, depth) in [(0.92, 0.89), (1.1, 0.89), (1.2, 1.15), (1.4, 1.38), (2.3, 2.21), (4.0, 2.21)] {
            assert_eq!(hardware_outer(Nut, "M6", gauge, None).unwrap().depth, depth);
        }
        assert_eq!(hardware_outer(Nut, "M8", 2.3, None).unwrap().depth, 2.21);
        assert_eq!(hardware_outer(Nut, "M8", 1.3, None), None);
        // Both flush-nut tables permit the short code at 1.53, with the shorter length 1.50;
        // at 2.32 their longer code has length 2.30, which stays within either sheet face.
        assert_eq!(hardware_outer(FlushNut, "M3", 1.52, None), None);
        assert_eq!(hardware_outer(FlushNut, "M3", 1.53, None).unwrap().depth, 1.50);
        assert_eq!(hardware_outer(FlushNut, "M3", 2.32, None).unwrap().depth, 2.30);
        assert_eq!(hardware_outer(FlushNut, "M6", 3.18, None).unwrap().depth, 3.05);
    }

    #[test]
    fn blind_standoff_depth_uses_the_next_shorter_listed_length() {
        // Between 10 and 12 the minimum is still 4 mm; at 12 it becomes 5 mm. Every
        // breakpoint below is transcribed from the two agreed printed length columns.
        for (length, depth) in [
            (6.0, 3.2),
            (8.0, 4.0),
            (10.0, 4.0),
            (11.3, 4.0),
            (12.0, 5.0),
            (14.0, 6.5),
            (16.0, 6.5),
            (17.2, 6.5),
            (18.0, 9.5),
            (20.0, 9.5),
            (22.0, 9.5),
            (25.0, 9.5),
            (27.0, 9.5),
        ] {
            let outer = hardware_outer(Standoff, "M3", 1.7, Some(length)).unwrap();
            assert_eq!(
                (outer.shank_diameter, outer.head_diameter, outer.head_height, outer.depth, outer.bore_depth),
                (4.19, 0.0, 0.0, length, Some(depth))
            );
        }
        assert_eq!(hardware_outer(Standoff, "M3", 1.7, Some(5.9)), None);
        assert_eq!(hardware_outer(Standoff, "M3", 8.0, Some(8.0)), None);
    }

    #[test]
    fn outer_sizes_are_finite_and_fit_the_mounting_holes() {
        // The selected C is never above the mounting-hole diameter; every nut/flush shank
        // ends within the 3.7 mm sheet. A stud is precisely the thread's major diameter.
        for size in hardware_sizes() {
            let outer = hardware_outer(size.kind, size.thread, 3.7, Some(13.1)).unwrap();
            assert!(outer.shank_diameter <= size.hole);
            if !size.kind.has_length() {
                assert!(outer.depth <= 3.7);
            }
        }
        assert_eq!(hardware_outer(Stud, "M4", 2.1, Some(7.3)).unwrap().shank_diameter, 4.0);
        for bad in [f64::NAN, f64::INFINITY, -1.0, 0.0] {
            assert_eq!(hardware_outer(Nut, "M3", bad, None), None);
            assert_eq!(hardware_outer(Stud, "M3", 1.7, Some(bad)), None);
        }
        assert_eq!(hardware_outer(Nut, "M10", 1.7, None), None);
    }

    /// The local origin is the picked face, outward is +Z, and a 2 mm plate occupies -2..0.
    /// Annulus volume is pi/4 (outer diameter squared minus bore diameter squared) times length.
    /// A stud is a solid cylinder; a blind standoff subtracts only its 4 mm deep bore at L=9.
    #[test]
    #[cfg(feature = "solidcore")]
    fn standalone_press_in_parts_have_exact_local_geometry_without_a_document() {
        use cad_values::Vec3;
        use solidcraft_kernel::{self as kernel, BoolOp};
        use std::f64::consts::PI;

        for (kind, radius, z0, z1, volume, thread_start, thread_length) in [
            (Nut, 3.175, -1.38, 1.5, PI / 4.0 * ((6.35 * 6.35 - 9.0) * 1.5 + (4.2 * 4.2 - 9.0) * 1.38), -1.38, 2.88),
            (FlushNut, 2.175, -1.5, 0.0, PI / 4.0 * (4.35 * 4.35 - 9.0) * 1.5, -1.5, 1.5),
            (Stud, 1.5, -2.0, 7.0, PI / 4.0 * 9.0 * 9.0, 0.0, 7.0),
            (Standoff, 2.095, -2.0, 7.0, PI / 4.0 * (4.19 * 4.19 * 9.0 - 9.0 * 4.0), 3.0, 4.0),
        ] {
            let length = kind.has_length().then_some(9.0);
            let part = crate::hardware_part::hardware_part(kind, "M3", length, 2.0).unwrap();
            let actual = kernel::measure_mass(&part.body).unwrap().volume;
            assert!((actual - volume).abs() < 1e-7 * volume, "{kind:?}: {actual} vs {volume}");
            let bounds = part.body.exact_bounds().unwrap();
            for (got, want) in [bounds.min.x, bounds.min.y, bounds.min.z, bounds.max.x, bounds.max.y, bounds.max.z]
                .into_iter()
                .zip([-radius, -radius, z0, radius, radius, z1])
            {
                assert!((got - want).abs() < 1e-7, "{kind:?}: {got} vs {want}");
            }
            assert_eq!(part.thread.size.designation, "M3");
            assert_eq!(part.thread.internal, kind != Stud);
            assert!((part.thread.cylinder.base.z - thread_start).abs() < 1e-7);
            assert!((part.thread.cylinder.length - thread_length).abs() < 1e-7);
            assert_eq!(part.thread.cylinder.axis, Vec3::Z);
            // A 20 x 16 x 2 dummy plate with the catalogue mounting hole has no common solid
            // with the part: only its shank is inside -2..0, and C never exceeds the hole size.
            let plate = kernel::box_solid(Vec3::new(-10.0, -8.0, -2.0), Vec3::new(10.0, 8.0, 0.0)).unwrap();
            let hole_radius = hardware_size(kind, "M3").unwrap().hole / 2.0;
            let tool = kernel::cylinder(Vec3::new(0.0, 0.0, -2.0), Vec3::Z, hole_radius, 2.0).unwrap();
            let plate = kernel::boolean(&plate, &tool, BoolOp::Cut).unwrap().unwrap();
            assert!(kernel::boolean(&plate, &part.body, BoolOp::Intersect).unwrap().is_none(), "{kind:?}");
        }
    }

    #[test]
    fn standalone_press_in_parts_refuse_unavailable_dimensions() {
        // No outer row exists for M10. L=2 reaches only the picked face of a 2 mm plate;
        // a blind standoff must reach its first listed 6 mm length before it has a part.
        assert!(crate::hardware_part::hardware_part(Nut, "M10", None, 2.0).is_err());
        assert!(crate::hardware_part::hardware_part(Stud, "M3", Some(2.0), 2.0).is_err());
        let short = crate::hardware_part::hardware_part(Standoff, "M3", Some(5.7), 2.0).unwrap_err().to_string();
        assert!(short.contains("at least 6 mm") && short.contains("no hardware part"), "{short}");
        for bad in [f64::NAN, f64::INFINITY, 0.0, -2.0] {
            assert!(crate::hardware_part::hardware_part(Nut, "M3", None, bad).is_err());
            assert!(crate::hardware_part::hardware_part(Stud, "M3", Some(bad), 2.0).is_err());
        }
    }
}
