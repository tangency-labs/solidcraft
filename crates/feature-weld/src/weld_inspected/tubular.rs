//! A full penetration groove round the foot of a tube on another one, welded from one side without backing, held against
//! AWS D1.1/D1.1M:2025 10.10.2 and Table 10.7 (H125): for the local dihedral angle Ψ at each place Table 10.6 gives a
//! detail, A to D, and that one the root opening, the groove angle and the weld's size. Where two details overlap either
//! will do. Box sections too (Figure 10.7).

use cad_geom::branch_foot::BranchFoot;

use super::{Family, Fixed, Found, INCH, Inspected, Looked, mm_in_words, told_degrees, told_mm, within};
use crate::weld::{BACKING_ROOTS, WeldSettings};

/// Where the limits come from.
pub(crate) const TABLE: Fixed = "AWS D1.1:2025 10.10.2, Table 10.7";

/// One place round the foot.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place {
    pub foot: BranchFoot,
    /// The root opening as modelled.
    pub opening: f64,
    /// How high the part of the wall's end is that is not cut (the root face).
    pub land: f64,
    /// The standing tube's wall.
    pub wall: f64,
    pub at: [f64; 3],
}

/// The details with their angles Ψ (Table 10.6), and none under or over them.
const DETAILS: [(char, [f64; 2]); 4] = [('A', [135.0, 180.0]), ('B', [50.0, 150.0]), ('C', [30.0, 75.0]), ('D', [15.0, 40.0])];

/// The table's two columns of processes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
    /// SMAW and FCAW-S.
    Shielded,
    /// GMAW-S and FCAW-G.
    Gas,
}

/// The columns a weld by `process` (ISO 4063) may be read in: both where it names none, none for a process the table is
/// not for. (Note 1: no spray transfer. One by MIG or MAG that does not say its transfer is read as short-circuiting.)
fn columns(process: Option<&str>) -> &'static [Column] {
    let Some(process) = process.map(str::trim).filter(|p| !p.is_empty()) else { return &[Column::Shielded, Column::Gas] };
    let (number, transfer) = process.split_once('-').map_or((process, None), |(number, letter)| (number, Some(letter)));
    match number {
        "111" | "114" => &[Column::Shielded],
        "132" | "136" => &[Column::Gas],
        "13" | "131" | "133" | "135" | "138" if transfer.is_none_or(|letter| letter == "D") => &[Column::Gas],
        _ => &[],
    }
}

/// Whether the table is for the weld `s`, if it is one between tubes.
pub(crate) fn covers(s: &WeldSettings) -> bool {
    s.weld_type == "butt"
        && Family::of_weld(&s.symbol_standard, s.quality.as_deref()) == Family::Aws
        && s.penetration != "partial"
        && !s.both_sides
        && !BACKING_ROOTS.contains(&s.root.as_str())
        && s.root != "backing_run"
        && !s.groove.starts_with("flare")
        && !columns(s.process.as_deref()).is_empty()
}

/// What is off round the foot of the weld `s`, each value where it is farthest off in each detail; `inches`: by the
/// table's values in inches.
pub(crate) fn off(s: &WeldSettings, places: &[Place], inches: bool) -> Option<Inspected> {
    let mut worst: Vec<(char, f64, Found)> = Vec::new();
    for (detail, found) in places.iter().flat_map(|place| place.off(s, inches)) {
        let by = (found.value - found.past).abs();
        match worst.iter_mut().find(|(own, _, other)| *own == detail && other.what == found.what) {
            Some(known) if by > known.1 => *known = (detail, by, found),
            Some(_) => {}
            None => worst.push((detail, by, found)),
        }
    }
    let found: Vec<Found> = worst.into_iter().map(|(_, _, found)| found).collect();
    (!found.is_empty()).then_some(Inspected { found, source: TABLE })
}

impl Place {
    /// What is off here, by the detail and the column it suits best.
    fn off(&self, s: &WeldSettings, inches: bool) -> Vec<(char, Found)> {
        let angle = told_degrees(self.foot.dihedral.to_degrees());
        let [x, y, z] = self.at;
        let near = format!("near x {x:.1} mm, y {y:.1} mm, z {z:.1} mm");
        let details = DETAILS.into_iter().filter(|(_, [least, most])| (*least..=*most).contains(&angle));
        let tried = details.flat_map(|(detail, _)| columns(s.process.as_deref()).iter().map(move |column| (detail, *column)));
        let best = tried
            .map(|(detail, column)| {
                let place = format!("where the tubes meet at {angle:.1}°, detail {detail}, {near}");
                (detail, self.by(detail, column, angle, s, inches, &place))
            })
            .min_by_key(|(_, found)| found.len());
        let Some((detail, found)) = best else {
            let limit = format!("15° to 180°, {near}");
            return vec![('-', Found::outside(Looked::TubeAngle, angle, [15.0, 180.0], limit))];
        };
        found.into_iter().map(|found| (detail, found)).collect()
    }

    /// What is off at the angle Ψ `angle` by one detail and column.
    fn by(&self, detail: char, column: Column, angle: f64, s: &WeldSettings, inches: bool, place: &str) -> Vec<Found> {
        let mm = |sixteenths: f64, mm: f64| if inches { sixteenths * INCH / 16.0 } else { mm };
        let any = f64::INFINITY;
        let mut found = Vec::new();
        let groove = told_degrees(self.foot.included.to_degrees());
        // (footnote a: C and D are not prequalified under 30 degrees)
        let band @ [least, most] = match detail {
            'A' => [45.0, 90.0],
            'B' => [37.5, if angle <= 105.0 { 60.0 } else { any }],
            'C' => [told_degrees(angle / 2.0).max(30.0), 40.0],
            _ => [30.0, any],
        };
        if !(least..=most).contains(&groove) {
            let limit = if most.is_finite() { format!("{least}° to {most}° {place}") } else { format!("at least {least}° {place}") };
            found.push(Found::outside(Looked::GrooveAngle, groove, band, limit));
        } else if s.groove != "j"
            && let Some(least) = match detail {
                'B' => Some(if angle > 105.0 { 45.0 } else { 10.0 }),
                'C' => Some(10.0),
                _ => None,
            }
        {
            // the end preparation ω: what the groove leaves of Ψ (Figure 10.9). Its 90 degrees at most give way to the groove
            // angle needed (footnote b)
            let cut = told_degrees(angle - groove);
            if cut < least {
                found.push(Found::outside(Looked::EndPreparation, cut, [least, any], format!("at least {least}° {place}")));
            }
        }
        // Figure 10.10: a fillet of half the wall at the toe, over 16 mm [5/8 in]; detail A is built up instead
        if detail != 'A' && self.wall > mm(10.0, 16.0) + SLACK {
            let throat = || s.size.get("a").copied().unwrap_or(crate::weld_build::ADDED_THROAT);
            let leg = if s.add_fillet { s.size.get("z").copied().unwrap_or_else(|| throat() * std::f64::consts::SQRT_2) } else { 0.0 };
            let least = self.wall / 2.0;
            if leg < least - SLACK {
                let limit = format!("at least {least:.2} mm on a wall of {:.2} mm, Figure 10.10, {place}", self.wall);
                found.push(Found::outside(Looked::ToeFillet, told_mm(leg), [least, any], limit));
            }
        }
        let opening = s.root_gap.unwrap_or(self.opening).max(0.0);
        let (small, wide) = (mm(1.0, 2.0), mm(4.0, 6.0));
        let gaps = match (detail, column) {
            ('A', _) => {
                let none_from = if column == Column::Shielded { 90.0 } else { 120.0 };
                Some([if groove > none_from { 0.0 } else { small }, mm(3.0, 5.0)])
            }
            ('B', Column::Gas) if groove <= 45.0 => Some([small, mm(5.0, 8.0)]),
            ('B', _) => Some([small, wide]),
            // (C and D give the backup weld's width instead)
            _ => None,
        };
        let gap = told_mm(opening);
        if let Some(band) = gaps.filter(|band| !within(*band, gap)) {
            found.push(Found::outside(Looked::RootGap, gap, band, format!("{} {place}", mm_in_words(band))));
        }
        // 10.10.2: no root face, or one of up to 2 mm [1/16 in]
        let land = told_mm(self.land);
        if land > told_mm(small) {
            found.push(Found::outside(Looked::RootFace, land, [0.0, small], format!("{} {place}", mm_in_words([0.0, small]))));
        }
        // (melted through where it is no higher than that)
        let root = usize::from(land <= told_mm(small));
        let foot = &self.foot;
        let slant = foot.slant(self.wall);
        let capped = slant.min(1.75 * self.wall);
        // each size with the least it may be: t_w, and in detail A L too
        let hollow = if s.face == "concave" { s.size.get("h").copied().unwrap_or(0.0) } else { 0.0 };
        let throat = (foot.depth[root] - hollow, self.wall);
        let sizes = match detail {
            'A' => vec![throat, (foot.to_face[root], capped)],
            'B' if angle > 90.0 => vec![throat],
            'B' => vec![(foot.along[root], slant)],
            // (an added fillet may be what the weld is built up by)
            _ if s.add_fillet => Vec::new(),
            _ => {
                let least = if detail == 'C' { capped } else { 2.0 * self.wall };
                let backup = backup_width(column, groove, mm).map(|width| foot.grown(width, opening));
                backup.map(|backup| (foot.along[root] - backup, least)).into_iter().collect()
            }
        };
        if let Some((size, least)) = sizes.into_iter().find(|(size, least)| *size < least - SLACK) {
            let limit = format!("at least {least:.2} mm {place}");
            found.push(Found::outside(Looked::WeldSize, told_mm(size.max(0.0)), [least, any], limit));
        }
        found
    }
}

/// How far under its least a size may read and still be it (mm): what is told has two places.
const SLACK: f64 = 0.01;

/// The width W the backup weld of details C and D has at most, for a groove of `groove` degrees; none under 15. At an angle
/// that two rows share, the smaller one.
fn backup_width(column: Column, groove: f64, mm: impl Fn(f64, f64) -> f64) -> Option<f64> {
    Some(match (column, groove) {
        (_, angle) if angle < 15.0 => return None,
        (Column::Shielded, angle) if angle >= 25.0 => mm(2.0, 3.0),
        (Column::Shielded, _) => mm(3.0, 5.0),
        (Column::Gas, angle) if angle >= 30.0 => mm(2.0, 3.0),
        (Column::Gas, angle) if angle >= 25.0 => mm(4.0, 6.0),
        (Column::Gas, angle) if angle >= 20.0 => mm(6.0, 10.0),
        (Column::Gas, _) => mm(8.0, 12.0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wall of 10 at Ψ, cut to φ, its root `depth`, `along` and `to_face` as worked out below.
    fn place(dihedral: f64, included: f64, opening: f64, [depth, along, to_face]: [f64; 3]) -> Place {
        let foot = BranchFoot {
            dihedral: dihedral.to_radians(),
            included: included.to_radians(),
            depth: [depth; 2],
            along: [along; 2],
            to_face: [to_face; 2],
        };
        Place { foot, opening, land: 0.0, wall: 10.0, at: [0.0; 3] }
    }

    fn weld(process: &str) -> WeldSettings {
        let (weld_type, symbol_standard) = ("butt".into(), "aws_a2_4_2020".into());
        WeldSettings { weld_type, symbol_standard, process: Some(process.into()), ..WeldSettings::default() }
    }

    fn told(s: &WeldSettings, place: Place, inches: bool) -> Vec<(Looked, f64, f64)> {
        off(s, &[place], inches).map_or(Vec::new(), |told| told.found.iter().map(|f| (f.what, f.value, f.past)).collect())
    }

    /// A place inside each detail, wall 10. A, 150 and 60 degrees, open 3: 10 / sin 150 + 3 / tan 30 = 25.2 along, 17.5
    /// asked. B, 90 and 45, open 3: 10 along. C, 60 and 40, touching: 22.4 along less the backup weld's 3 / tan 40 = 3.58
    /// is 18.8, 11.55 asked. D, 35 and 32, touching: root 17.43 behind the crossing, the cut meets the outer face at
    /// 17.43 x 0.6249 / 0.0753 = 144.6, less 3 / tan 32 = 4.8 (C takes it too). None is told of.
    #[test]
    fn a_place_inside_each_detail_is_not_told_h125() {
        for (angle, groove, opening, read) in [
            (150.0, 60.0, 3.0, [10.0, 20.0, 25.2]),
            (90.0, 45.0, 3.0, [10.0, 10.0, 10.0]),
            (60.0, 40.0, 0.0, [10.0, 22.4, 11.55]),
            (35.0, 32.0, 0.0, [10.0, 162.0, 17.43]),
        ] {
            assert!(told(&weld("111"), place(angle, groove, opening, read), false).is_empty(), "{angle}");
        }
    }

    /// Open 7 at 90 degrees: past 6 by SMAW, within 8 by FCAW-G with a groove of 45, and nothing told where the process is not
    /// named. 1.7 is under 2, and over an inch design's 1/16 in = 1.5875. At 25 degrees with a groove of 20, open 0: under
    /// 30, and 30 along less 5 / tan 20 = 13.74 leaves 16.26 of the 20 asked. A root face of 3 is over 2 and takes 3 of
    /// the wall's 10 at 120 degrees. At 12 degrees there is no detail.
    #[test]
    fn a_value_out_is_told_where_it_is_h125() {
        let wide = place(90.0, 45.0, 7.0, [10.0; 3]);
        assert_eq!(told(&weld("111"), wide, false), [(Looked::RootGap, 7.0, 6.0)]);
        assert!(told(&weld("136"), wide, false).is_empty() && told(&weld(""), wide, false).is_empty());
        let text = off(&weld("111"), &[wide], false).unwrap().text();
        assert!(text.contains("root gap 7.00 mm (2.00 mm to 6.00 mm where the tubes meet at 90.0°, detail B, near x 0.0 mm"), "{text}");
        let narrow = place(90.0, 45.0, 1.7, [10.0; 3]);
        assert_eq!([false, true].map(|inches| told(&weld("111"), narrow, inches).len()), [1, 0]);
        let sharp = place(25.0, 20.0, 0.0, [10.0, 30.0, 23.66]);
        assert_eq!(told(&weld("111"), sharp, false), [(Looked::GrooveAngle, 20.0, 30.0), (Looked::WeldSize, 16.26, 20.0)]);
        let mut blunt = place(120.0, 50.0, 3.0, [10.0; 3]);
        (blunt.land, blunt.foot.depth[0]) = (3.0, 7.0);
        assert_eq!(told(&weld("111"), blunt, false), [(Looked::RootFace, 3.0, 2.0), (Looked::WeldSize, 7.0, 10.0)]);
        assert_eq!(told(&weld("111"), place(12.0, 12.0, 0.0, [10.0; 3]), false), [(Looked::TubeAngle, 12.0, 15.0)]);
    }

    /// B at 60 degrees with a groove of 55 leaves an end cut to 5, under 10; at 120 with 80 one of 40, under 45. A wall of 20 needs
    /// a fillet of 10 at the toe: none and 8 are told, 10 is not, nor a wall of 16.
    #[test]
    fn the_end_preparation_and_the_toe_fillet_are_told_h130() {
        let cut = place(60.0, 55.0, 3.0, [10.0, 11.55, 11.55]);
        assert_eq!(told(&weld("111"), cut, false), [(Looked::EndPreparation, 5.0, 10.0)]);
        assert_eq!(told(&weld("111"), place(120.0, 80.0, 3.0, [10.0; 3]), false), [(Looked::EndPreparation, 40.0, 45.0)]);
        let walled = |wall: f64| Place { wall, ..place(90.0, 45.0, 3.0, [wall; 3]) };
        let with = |z: f64| WeldSettings { add_fillet: true, size: [("z".to_owned(), z)].into_iter().collect(), ..weld("111") };
        assert_eq!(told(&weld("111"), walled(20.0), false), [(Looked::ToeFillet, 0.0, 10.0)]);
        assert_eq!(told(&with(8.0), walled(20.0), false), [(Looked::ToeFillet, 8.0, 10.0)]);
        assert!(told(&with(10.0), walled(20.0), false).is_empty() && told(&weld("111"), walled(16.0), false).is_empty());
    }

    /// Not the table's: TIG, spray transfer, both sides, a backing, a partial penetration, an ISO document.
    #[test]
    fn a_weld_the_table_is_not_for_is_not_read_h125() {
        let own = weld("135");
        assert!(covers(&own) && covers(&weld("135-D")) && !covers(&weld("135-S")) && !covers(&weld("141")));
        assert!(!covers(&WeldSettings { both_sides: true, ..own.clone() }));
        assert!(!covers(&WeldSettings { root: BACKING_ROOTS[0].into(), ..own.clone() }));
        assert!(!covers(&WeldSettings { penetration: "partial".into(), ..own.clone() }));
        assert!(!covers(&WeldSettings { symbol_standard: "iso2553_2019_a".into(), ..own }));
    }
}
