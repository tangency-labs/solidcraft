//! What is told of a joint before it is welded (#24180 W70), notices only: a groove whose preparation lies
//! outside its row of ISO 9692-1, or off the values asked by more than AWS D1.1 allows, and a joint that
//! pulls on a thick plate through its thickness (lamellar tearing). Each value is one of a standard's.
//! What a weld is built from is not changed by any of it.

use cad_geom::channel_cut::{ChannelCut, WallCut, beside_channel, channel_cut};
use cad_values::{Seg2, Vec2};

use crate::weld::{BACKING_ROOTS, WeldSettings};
use crate::weld_build::{Fixed, WeldNotice};
use crate::weld_groove::GroovePick;
use crate::weld_symbol_by_hand::{SideByHand, SymbolByHand};
use crate::weld_tolerance::Family;

pub(crate) mod tubular;

/// What was looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Looked {
    /// A groove's angle: α of both plates together, or the β of one.
    GrooveAngle,
    RootGap,
    RootFace,
    /// The thickness of the plates a groove is cut in.
    PlateThickness,
    /// The thickness of the part standing on another one's face.
    BranchThickness,
    /// A fillet's leg on such a joint.
    LegOnFace,
    /// The size of a groove weld round a tube on another one ([`tubular`]).
    WeldSize,
    /// The angle between the outsides of two such tubes.
    TubeAngle,
    /// The angle the end of such a tube is cut to, between its cut and its outside.
    EndPreparation,
    /// The fillet at the toe of such a groove weld round a thick tube.
    ToeFillet,
}

/// One value found off: `value` against a limit, in [`Found::rule`]'s unit.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Found {
    pub what: Looked,
    pub value: f64,
    /// The end of the limit that the value is past (a pull's: reached).
    pub past: f64,
    /// The whole limit in words.
    pub limit: String,
}

/// What one notice says: all that is off in one groove's preparation, or one pull through a part's thickness.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Inspected {
    pub found: Vec<Found>,
    /// The standard, its edition and its clause, table or figure.
    #[serde(deserialize_with = "crate::weld_build::read_fixed")]
    pub source: Fixed,
}

/// From how thick a branch, or how large a weld, a T or a corner joint that pulls on a part's surface needs
/// special attention in design, steel and detailing: AWS D1.1/D1.1M:2025 4.8.3, "3/4 in [20 mm] or greater", in
/// inches or in mm. Fillets count: it excepts none. For ISO documents too: EN 1993-1-8:2005 4.1(5) sends to
/// EN 1993-1-10.
fn through_thickness_from(inches: bool) -> f64 {
    if inches { 0.75 * INCH } else { 20.0 }
}
const THROUGH_THICKNESS: Fixed = "AWS D1.1:2025 4.8.3";

const INCH: f64 = 25.4;

/// `v` as it is told: to 0.01 mm, or 0.1 degree. A value told is never the limit it is told to be past.
fn told_mm(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
fn told_degrees(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// Whether a branch or a leg of `mm` may need [`THROUGH_THICKNESS`]'s attention, in inches or in mm.
pub(crate) fn heavy(mm: f64) -> bool {
    told_mm(mm) >= through_thickness_from(true).min(through_thickness_from(false))
}

/// A joint that pulls on a part's surface, for `what` of `mm`; none under [`through_thickness_from`].
pub(crate) fn pull(what: Looked, mm: f64, inches: bool) -> Option<Inspected> {
    let (value, from) = (told_mm(mm), through_thickness_from(inches));
    let limit = if inches { format!("{from:.2} mm") } else { format!("{from:.0} mm") };
    (value >= from).then(|| Inspected { found: vec![Found { what, value, past: from, limit }], source: THROUGH_THICKNESS })
}

/// What `look` finds in a design in inches or in mm, as notices for this one (`inches`). Where the other unit's
/// values would say something else, that is kept too: the design's unit may change under a weld built.
pub(crate) fn notices(look: impl Fn(bool) -> Vec<Inspected>, inches: bool) -> Vec<WeldNotice> {
    let own = look(inches);
    let unit = (own != look(!inches)).then_some(WeldNotice::InspectedIn { inches });
    own.into_iter().map(WeldNotice::Inspected).chain(unit).collect()
}

impl Found {
    /// `value` outside `least` to `most`, in words `limit`.
    fn outside(what: Looked, value: f64, [least, most]: [f64; 2], limit: String) -> Self {
        Self { what, value, past: if value <= least { least } else { most }, limit }
    }

    /// What it is about in a word that stays the same, and the unit of its numbers, for a list of findings (W69).
    pub fn rule(&self) -> (&'static str, &'static str) {
        match self.what {
            Looked::GrooveAngle => ("preparation_angle", "deg"),
            Looked::RootGap => ("root_gap", "mm"),
            Looked::RootFace => ("root_face", "mm"),
            Looked::PlateThickness => ("preparation_thickness", "mm"),
            Looked::BranchThickness | Looked::LegOnFace => ("through_thickness", "mm"),
            Looked::WeldSize => ("weld_size", "mm"),
            Looked::TubeAngle => ("dihedral_angle", "deg"),
            Looked::EndPreparation => ("end_preparation", "deg"),
            Looked::ToeFillet => ("toe_fillet", "mm"),
        }
    }

    /// Its value and its limit in words.
    fn text(&self) -> String {
        let Self { what, value, limit, .. } = self;
        match what {
            Looked::GrooveAngle => format!("groove angle {value:.1}° ({limit})"),
            Looked::RootGap => format!("root gap {value:.2} mm ({limit})"),
            Looked::RootFace => format!("root face {value:.2} mm ({limit})"),
            Looked::PlateThickness => format!("plates {value:.2} mm thick ({limit})"),
            Looked::BranchThickness => format!("joins a part {value:.2} mm thick to another part's face"),
            Looked::LegOnFace => format!("has legs of {value:.2} mm on another part's face"),
            Looked::WeldSize => format!("weld size {value:.2} mm ({limit})"),
            Looked::TubeAngle => format!("angle between the tubes {value:.1}° ({limit})"),
            Looked::EndPreparation => format!("end of the tube cut to {value:.1}° ({limit})"),
            Looked::ToeFillet => format!("added fillet with legs of {value:.2} mm ({limit})"),
        }
    }
}

impl Inspected {
    /// All that was found, in words.
    pub(crate) fn said(&self) -> String {
        self.found.iter().map(Found::text).collect::<Vec<_>>().join(", ")
    }

    /// The notice in words, for the user.
    pub fn text(&self) -> String {
        let (source, said) = (self.source, self.said());
        match self.found.first() {
            Some(Found { what: Looked::BranchThickness | Looked::LegOnFace, limit, .. }) => format!(
                "This weld {said}. If the joint carries a pull, it pulls the other part apart through its thickness (lamellar tearing): \
                 {source} asks special attention in design, steel and detailing from {limit} on. A notice only."
            ),
            _ => format!("Joint preparation outside {source}: {said}. A notice only: the weld is built all the same."),
        }
    }
}

/// A groove's preparation as modelled, read where its bead is built.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Prepared {
    cut: ChannelCut,
    /// How thick each part is beside the groove, on its arrow side.
    pub thickness: [Option<f64>; 2],
    /// Whether the second part is a T joint's through part.
    pub through: bool,
    /// Whether the two parts lie side by side: no T or corner joint.
    pub butt: bool,
}

/// How far (mm) beside the groove a plate's thickness is read, as the groove builder reads it.
const ASIDE: f64 = 1.0;

impl Prepared {
    /// The preparation of the groove between `picks`, whose `walls` run down from the parts' outer faces;
    /// `through` and `butt` as its fields. `place` puts a point of the section in space and `down` is the way
    /// down into the groove there.
    pub fn read(
        picks: [&GroovePick<'_>; 2],
        walls: &[Vec<Seg2>; 2],
        [through, butt]: [bool; 2],
        place: &dyn Fn(Vec2) -> [f64; 3],
        down: [f64; 3],
        tol: f64,
    ) -> Option<Self> {
        let walls = [walls[0].as_slice(), walls[1].as_slice()];
        let thick = |pick: &GroovePick<'_>, from: Vec2| {
            let hits = pick.part.face_hits_by_ray(place(from), down).ok()?;
            let top = hits.first().filter(|hit| hit.face == pick.outer)?;
            hits.iter().map(|hit| hit.distance - top.distance).find(|t| *t > tol)
        };
        let cut = channel_cut(walls, tol)?;
        let [left, right] = beside_channel(walls, ASIDE)?;
        // (beside a groove read through both its cuts the ray may come out in the far one: as thick as the wall is high)
        let thickness = if cut.twice() { cut.height.map(Some) } else { [thick(picks[0], left), thick(picks[1], right)] };
        Some(Self { cut, thickness, through, butt })
    }

    /// The preparation of the groove whose `walls` run from the parts' outer faces to their backs, so that each part is as
    /// thick as its wall is high; `through` and `butt` as its fields.
    pub fn of_walls(walls: &[Vec<Seg2>; 2], [through, butt]: [bool; 2], tol: f64) -> Option<Self> {
        let cut = channel_cut([walls[0].as_slice(), walls[1].as_slice()], tol)?;
        Some(Self { cut, thickness: cut.height.map(Some), through, butt })
    }

    /// This preparation, read from the arrow side of a groove cut from both faces of its parts, with `other`, the same read
    /// from the other side. (A part is as thick as the farther of the two rays runs: one may come out in the other cut.)
    pub fn and_other_side(self, other: &Self) -> Self {
        let [[a, b], [p, q]] = [self.thickness, other.thickness];
        let most = |t: Option<f64>, u: Option<f64>| Some(t?.max(u?));
        Self { cut: ChannelCut { under: other.cut.walls, ..self.cut }, thickness: [most(a, p), most(b, q)], ..self }
    }

    /// Square ends that touch, as thick as `thickness` where a table's row is for them.
    pub fn shut(thickness: Option<f64>) -> Self {
        Self { cut: ChannelCut::default(), thickness: [thickness; 2], through: false, butt: true }
    }

    /// What is off in the preparation of the groove welded by the weld `s`, all of it in one; `tube`: between the ends of
    /// tubes, `inches`: by the inch values of a standard that gives both.
    pub fn told(&self, s: &WeldSettings, tube: bool, inches: bool) -> Option<Inspected> {
        match Family::of_weld(&s.symbol_standard, s.quality.as_deref()) {
            Family::Iso => self.off_its_row(s),
            Family::Aws => self.off_as_asked(s, tube, inches),
            // (aluminium's preparations are ISO 9692-3's)
            Family::AwsInch | Family::IsoAluminium => None,
        }
    }

    /// The values outside the row ISO 9692-1 gives the groove: Table 1's welded from one side, Table 2's from both or with
    /// a run on the back. None for a groove that is not the one the weld names, one the tables have no row for, a process
    /// the row is not for, and a partial penetration (clause 1: its preparation may differ from the tables'). The depths of a
    /// groove cut from both faces are not looked at: each is "about" its value.
    fn off_its_row(&self, s: &WeldSettings) -> Option<Inspected> {
        let groove = s.groove.as_str();
        let any = f64::INFINITY;
        let double = DOUBLE.contains(&groove);
        if s.penetration == "partial" || (double && !s.both_sides) {
            return None;
        }
        // each prepared plate's two cuts, from its arrow side and from the other one, and its thickness
        let cut = self.cut.walls.into_iter().zip(self.cut.under).zip(self.thickness);
        let cut = cut.filter(|((near, far), _)| near.depth > 0.0 || far.depth > 0.0);
        let plates: Vec<([WallCut; 2], f64)> = cut.map(|((near, far), t)| Some(([near, far], t?))).collect::<Option<_>>()?;
        let turns = matches!(groove, "u" | "j" | "uu" | "jj");
        let as_named = |[near, far]: [WallCut; 2]| {
            let far_too = if double { far.depth > 0.0 && far.turns == turns } else { far.depth <= 0.0 };
            near.depth > 0.0 && near.turns == turns && far_too
        };
        let sides = match groove {
            "square" => 0,
            "v" | "y" | "u" | "x" | "uu" => 2,
            _ => 1,
        };
        if plates.len() != sides || !plates.iter().all(|(cuts, _)| as_named(*cuts)) {
            return None;
        }
        let t = told_mm(match (sides, self.thickness) {
            // (square ends on another part's face are beam welds' alone: refs 1.12, 1.13 and 2.12)
            (0, [Some(a), Some(b)]) if self.butt => a.min(b),
            (0, _) => return None,
            _ => plates.iter().map(|(_, t)| *t).fold(any, f64::min),
        });
        let faces: Vec<f64> = plates.iter().map(|([near, far], t)| told_mm((t - near.depth - far.depth).max(0.0))).collect();
        let process = s.process.as_deref().map(str::trim).filter(|p| !p.is_empty());
        let backing = BACKING_ROOTS.contains(&s.root.as_str());
        let row = if !backing && (s.both_sides || s.root == "backing_run") {
            Row::of_both(groove, t, faces.iter().any(|c| *c > 2.0), process)?
        } else {
            Row::of(groove, backing, t, process)?
        };
        if !process.is_none_or(|p| row.processes.iter().any(|own| p.starts_with(*own))) {
            return None;
        }
        let mut found = Vec::new();
        let mut off = |what, value: f64, band: [f64; 2], limit: String| found.push(Found::outside(what, value, band, limit));
        if !row.takes(t) {
            off(Looked::PlateThickness, t, row.plates, row.plates_in_words());
        }
        let leans = |side: usize| -> Vec<f64> { plates.iter().map(|(cuts, _)| cuts[side].lean.to_degrees()).collect() };
        let angles_of = |side: usize| if row.each { leans(side) } else { vec![leans(side).iter().sum()] };
        let angles: Vec<f64> = (0..if double { 2 } else { 1 }).flat_map(angles_of).collect();
        // (footnote a: larger or asymmetric in position PC)
        if let Some([least, most]) = row.angle.filter(|_| s.position.as_deref() != Some("PC"))
            && let Some(angle) = angles.into_iter().map(told_degrees).find(|a| !(least..=most).contains(a))
        {
            off(Looked::GrooveAngle, angle, [least, most], format!("{least:.0}° to {most:.0}°"));
        }
        let gap = self.gap(s);
        // (square ends that touch are a seam with no gap to measure: told of their thickness alone)
        if !within(row.gap, gap) && (sides > 0 || gap > 0.0) {
            off(Looked::RootGap, gap, row.gap, mm_in_words(row.gap));
        }
        if let Some(face) = row.root_face
            && let Some(c) = faces.into_iter().find(|c| !within(face, *c))
        {
            off(Looked::RootFace, c, face, mm_in_words(face));
        }
        (!found.is_empty()).then_some(Inspected { found, source: row.source })
    }

    /// The root gap the weld `s` is built at: the one asked in place of the plates' own.
    fn gap(&self, s: &WeldSettings) -> f64 {
        told_mm(s.root_gap.unwrap_or(self.cut.foot).max(0.0))
    }

    /// The groove angle and the root gap off those asked on the weld's symbol by more than AWS D1.1/D1.1M:2025
    /// 7.21.4.1 and Figure 7.3 allow in assembly, with `inches` its values in inches. Tubes too (10.23.2.1), but for a full
    /// penetration butt joint of theirs (`tube`) welded from one side with no backing, which Table 10.13 gives its own.
    /// (A root face is asked nowhere for a weld on parts, and a gap asked on the weld is the one it is built at.)
    fn off_as_asked(&self, s: &WeldSettings, tube: bool, inches: bool) -> Option<Inspected> {
        let twice = s.both_sides && DOUBLE.contains(&s.groove.as_str());
        // (a groove cut from both faces, read on one of them only)
        if twice && !self.cut.twice() {
            return None;
        }
        let set = s.symbol_by_hand.as_ref()?;
        let (arrow, other) = (&set.arrow_side, &set.other_side);
        let on_symbol = if s.side == "other" && !s.both_sides { other } else { arrow };
        let mut found = Vec::new();
        let sizes = |sixteenths: f64, mm: f64| if inches { sixteenths * INCH / 16.0 } else { mm };
        let (small, wide, strip) = (sizes(1.0, 2.0), sizes(2.0, 3.0), sizes(4.0, 6.0));
        let full = s.penetration != "partial";
        // (the table's rows: SMAW, GMAW and FCAW. TIG has none, so 7.21.4.1's values stay its own)
        let in_table = s.process.as_deref().is_none_or(|p| ["111", "114", "13"].iter().any(|own| p.trim().starts_with(*own)));
        let (under, over, wider, source) = match s.root.as_str() {
            // with backing, backgouged for the run on the back, and neither
            root if BACKING_ROOTS.contains(&root) => (small, strip, 10.0, "AWS D1.1:2025 Figure 7.3 (B)"),
            "backing_run" => (wide, small, 10.0, "AWS D1.1:2025 Figure 7.3 (C)"),
            // (5.4.2.1: from both sides without backgouging is no full penetration weld)
            _ if s.both_sides && full => (wide, small, 10.0, "AWS D1.1:2025 Figure 7.3 (C)"),
            _ if tube && self.butt && full && !s.both_sides && in_table => (small, small, 5.0, "AWS D1.1:2025 10.23.2.1, Table 10.13"),
            _ => (small, small, 10.0, "AWS D1.1:2025 Figure 7.3 (A)"),
        };
        let angle_of = |cut: [WallCut; 2]| told_degrees(cut.iter().map(|wall| wall.lean.to_degrees()).sum());
        let mut angles = vec![(on_symbol, angle_of(self.cut.walls))];
        if twice {
            angles.push((other, angle_of(self.cut.under)));
        }
        for (side, angle) in angles {
            if let Some(asked) = side.angle_deg.flatten()
                && let band @ [least, most] = [asked - 5.0, asked + wider]
                && !within(band, angle)
            {
                let limit = format!("{least:.1}° to {most:.1}° for the {asked:.1}° asked");
                found.push(Found::outside(Looked::GrooveAngle, angle, band, limit));
            }
        }
        let gap = self.gap(s);
        if let Some(asked) = on_symbol.gap_mm.flatten()
            && let band @ [least, most] = [(asked - under).max(0.0), asked + over]
            && !within(band, gap)
        {
            let limit = format!("{least:.2} mm to {most:.2} mm for the {asked:.2} mm asked");
            found.push(Found::outside(Looked::RootGap, gap, band, limit));
        }
        (!found.is_empty()).then_some(Inspected { found, source })
    }
}

/// Whether `v` lies in `band`, to what is told of it.
fn within([least, most]: [f64; 2], v: f64) -> bool {
    v >= told_mm(least) && v <= told_mm(most)
}

/// `band` in words: `mm` after each number, which an inch design's words are turned by, and two places, which leave it
/// three (1 mm is 0.039 in, not 0.0).
fn mm_in_words([least, most]: [f64; 2]) -> String {
    if most.is_infinite() {
        format!("at least {least:.2} mm")
    } else if least > 0.0 {
        format!("{least:.2} mm to {most:.2} mm")
    } else {
        format!("at most {most:.2} mm")
    }
}

/// The grooves cut from both faces of the parts.
const DOUBLE: [&str; 4] = ["x", "k", "uu", "jj"];

/// The processes most rows of [`Row`]'s table recommend, by ISO 4063 number.
const ARC: &[&str] = &["111", "13", "141"];

/// A row of ISO 9692-1:2004 Table 1, joints welded from one side by arc welding, or of its Table 2, welded from both.
struct Row {
    source: Fixed,
    /// The processes it is for, each by how its number begins.
    processes: &'static [&'static str],
    /// The plates' thickness: over the first, or from it with `from`, up to the second.
    plates: [f64; 2],
    from: bool,
    /// The groove angle, where the row gives a range: of `each` prepared plate (β), else of both together (α).
    angle: Option<[f64; 2]>,
    each: bool,
    gap: [f64; 2],
    root_face: Option<[f64; 2]>,
}

impl Row {
    /// The row of `groove` welded from one side, on a backing strip with `backing`, in plates `t` thick. None where the
    /// table has none of its own (no row draws a broad root face on one plate). `process`: the weld's, where it names one.
    fn of(groove: &str, backing: bool, t: f64, process: Option<&str>) -> Option<Self> {
        let any = f64::INFINITY;
        let by = |own: &str| process.is_some_and(|p| p.starts_with(own));
        let square = |source, processes, most: f64, gap| Self {
            source,
            processes,
            plates: [0.0, most],
            from: false,
            angle: None,
            each: false,
            gap,
            root_face: None,
        };
        Some(match groove {
            // (beams: a gap of up to 1 by laser "with filler metal", none without; by electron beam on a backing alone, with no gap
            // given. A V by laser has none given either)
            "square" if by("52") => square("ISO 9692-1:2004, Table 1, ref. 1.2.2", &["52"], 15.0, [0.0, 1.0]),
            "square" if by("51") && backing => square("ISO 9692-1:2004, Table 1, ref. 1.2.3", &["51"], 100.0, [0.0, any]),
            "square" if by("51") => return None,
            "v" if by("52") => Self {
                source: "ISO 9692-1:2004, Table 1, ref. 1.3",
                processes: &["52"],
                plates: [8.0, 12.0],
                from: false,
                angle: Some([6.0, 8.0]),
                each: false,
                gap: [0.0, any],
                root_face: Some([0.0, 2.0]),
            },
            // (a gap "about the thickness" but for process 13, which has a row from 3 mm on alone)
            "square" if by("13") && t <= 3.0 => return None,
            "square" => Self {
                // (111 and 3 stand in ref. 1.2.1 alone, 13 in 1.2.2 alone)
                source: if by("13") || (t > 4.0 && !by("3") && !by("111")) {
                    "ISO 9692-1:2004, Table 1, ref. 1.2.2"
                } else {
                    "ISO 9692-1:2004, Table 1, ref. 1.2.1"
                },
                processes: &["3", "111", "13", "141"],
                plates: [if by("13") { 3.0 } else { 0.0 }, if by("3") || by("111") { 4.0 } else { 8.0 }],
                from: false,
                angle: None,
                each: false,
                gap: if by("13") { [6.0, 8.0] } else { [0.0, any] },
                root_face: None,
            },
            "v" if backing && t > 16.0 => Self {
                source: "ISO 9692-1:2004, Table 1, ref. 1.4",
                processes: &["111", "13"],
                plates: [16.0, any],
                from: false,
                angle: Some([5.0, 20.0]),
                each: true,
                gap: [5.0, 15.0],
                root_face: None,
            },
            "v" => Self {
                source: "ISO 9692-1:2004, Table 1, ref. 1.3",
                processes: &["3", "111", "13", "141"],
                plates: [3.0, 10.0],
                from: false,
                angle: Some([40.0, 60.0]),
                each: false,
                gap: [0.0, 4.0],
                root_face: Some([0.0, 2.0]),
            },
            // (α is "about 60°": no range to be outside of)
            "y" => Self {
                source: "ISO 9692-1:2004, Table 1, ref. 1.5",
                processes: ARC,
                plates: [5.0, 40.0],
                from: true,
                angle: None,
                each: false,
                gap: [1.0, 4.0],
                root_face: Some([2.0, 4.0]),
            },
            "u" => Self {
                source: "ISO 9692-1:2004, Table 1, ref. 1.8",
                processes: ARC,
                plates: [12.0, any],
                from: false,
                angle: Some([8.0, 12.0]),
                each: true,
                gap: [0.0, 4.0],
                root_face: Some([0.0, 3.0]),
            },
            "bevel" if backing && t > 16.0 => Self {
                source: "ISO 9692-1:2004, Table 1, ref. 1.10",
                processes: ARC,
                plates: [16.0, any],
                from: false,
                angle: Some([15.0, 60.0]),
                each: true,
                // ("about 12" for processes 13 and 141: no range to be outside of)
                gap: if process.is_none_or(|p| p.starts_with("111")) { [6.0, 12.0] } else { [0.0, any] },
                root_face: None,
            },
            "bevel" => Self {
                source: "ISO 9692-1:2004, Table 1, ref. 1.9",
                processes: ARC,
                plates: [3.0, 10.0],
                from: false,
                angle: Some([35.0, 60.0]),
                each: true,
                gap: [2.0, 4.0],
                root_face: Some([1.0, 2.0]),
            },
            "j" => Self {
                source: "ISO 9692-1:2004, Table 1, ref. 1.11",
                processes: ARC,
                plates: [16.0, any],
                from: false,
                angle: Some([10.0, 20.0]),
                each: true,
                gap: [2.0, 4.0],
                root_face: Some([1.0, 2.0]),
            },
            _ => return None,
        })
    }

    /// The row of `groove` welded from both sides, or with a run on its back ("sealing run"), in plates `t` thick; `broad`:
    /// with a root face over 2 mm (a double V's own row). What the table gives as "about" a value has no range to be
    /// outside of: a square gap but by process 13, a V's 60 degrees by 111 and 141, a U's root face.
    fn of_both(groove: &str, t: f64, broad: bool, process: Option<&str>) -> Option<Self> {
        let any = f64::INFINITY;
        let by = |own: &str| process.is_some_and(|p| p.starts_with(own));
        let v = if by("111") || by("141") { None } else { Some([40.0, 60.0]) };
        let (bevel, bowl, j) = (Some([35.0, 60.0]), Some([8.0, 12.0]), Some([10.0, 20.0]));
        let row = |source, plates, angle, gap, root_face| Self { source, processes: ARC, plates, from: false, angle, each: true, gap, root_face };
        let both = |of: Self| Self { each: false, ..of };
        let from = |of: Self| Self { from: true, ..of };
        Some(match groove {
            "square" if by("52") => Self { processes: &["52"], ..row("ISO 9692-1:2004, Table 2, ref. 2.1", [0.0, 15.0], None, [0.0, 0.0], None) },
            "square" => row("ISO 9692-1:2004, Table 2, ref. 2.1", [0.0, 8.0], None, [0.0, if by("13") { t / 2.0 } else { any }], None),
            "v" => from(both(row("ISO 9692-1:2004, Table 2, ref. 2.2", [3.0, 40.0], v, [0.0, 3.0], Some([0.0, 2.0])))),
            "y" => both(row("ISO 9692-1:2004, Table 2, ref. 2.3", [10.0, any], v, [1.0, 3.0], Some([2.0, 4.0]))),
            "x" if broad => both(row("ISO 9692-1:2004, Table 2, ref. 2.4", [10.0, any], v, [1.0, 4.0], Some([2.0, 6.0]))),
            "x" => both(row("ISO 9692-1:2004, Table 2, ref. 2.5", [10.0, any], v, [1.0, 3.0], Some([0.0, 2.0]))),
            "u" => {
                let least = if by("111") || by("13") { 1.0 } else { 0.0 };
                row("ISO 9692-1:2004, Table 2, ref. 2.6", [12.0, any], bowl, [least, 3.0], None)
            }
            "uu" => from(row("ISO 9692-1:2004, Table 2, ref. 2.7", [30.0, any], bowl, [0.0, 3.0], None)),
            "bevel" => from(row("ISO 9692-1:2004, Table 2, ref. 2.8", [3.0, 30.0], bevel, [1.0, 4.0], Some([0.0, 2.0]))),
            "k" => row("ISO 9692-1:2004, Table 2, ref. 2.9", [10.0, any], bevel, [1.0, 4.0], Some([0.0, 2.0])),
            "j" => row("ISO 9692-1:2004, Table 2, ref. 2.10", [16.0, any], j, [1.0, 3.0], Some([2.0, any])),
            "jj" => row("ISO 9692-1:2004, Table 2, ref. 2.11", [30.0, any], j, [0.0, 3.0], None),
            _ => return None,
        })
    }

    fn takes(&self, t: f64) -> bool {
        let [least, most] = self.plates;
        (t > least || (self.from && t >= least)) && t <= most
    }

    fn plates_in_words(&self) -> String {
        let [least, most] = self.plates;
        if least <= 0.0 {
            return mm_in_words(self.plates);
        }
        let over = if self.from { "" } else { "over " };
        let up_to = if most.is_finite() { format!(" to {most:.2} mm") } else { String::new() };
        format!("{over}{least:.2} mm{up_to}")
    }
}

impl WeldSettings {
    /// What the build reads of the values set on the symbol by hand: the root gap and the angle asked of an AWS
    /// document's groove ([`Prepared::told`]). None of it changes the bead.
    pub fn groove_asked_on_symbol(&self) -> Option<SymbolByHand> {
        let set = self.symbol_by_hand.as_ref().filter(|_| self.weld_type == "butt" && Family::of(&self.symbol_standard) == Family::Aws)?;
        let kept = |side: &SideByHand| SideByHand { gap_mm: side.gap_mm, angle_deg: side.angle_deg, ..SideByHand::default() };
        let asked = SymbolByHand { arrow_side: kept(&set.arrow_side), other_side: kept(&set.other_side), ..SymbolByHand::default() };
        (!asked.is_empty()).then_some(asked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ISO 9692-1:2004 Table 1 on a backing strip, over 16 mm: ref. 1.4 is for processes 111 and 13, not 141; ref. 1.10's gap
    /// is 6 to 12 for 111 and "about 12" for 13 and 141, no range. In an inch design the limits keep three places.
    #[test]
    fn a_row_is_for_its_own_processes_w70() {
        let steep = Row::of("v", true, 20.0, Some("141")).unwrap();
        assert!(steep.processes.contains(&"13") && !steep.processes.contains(&"141"));
        let gap = |process: Option<&str>| Row::of("bevel", true, 20.0, process).unwrap().gap;
        assert_eq!([gap(None), gap(Some("111"))], [[6.0, 12.0]; 2]);
        assert!(within(gap(Some("135")), 20.0) && !within(gap(Some("111")), 20.0));
        let bevel = Row::of("bevel", false, 8.0, None).unwrap();
        assert_eq!(bevel.plates_in_words(), "over 3.00 mm to 10.00 mm");
        assert_eq!(mm_in_words([0.0, 1.0]), "at most 1.00 mm");
    }

    /// Table 2: a V of 30 with a run on its back is within ref. 2.2 (3 to 40), over Table 1's 10; its 60 degrees are "about" for
    /// 111 and 141 and 40 to 60 for 13. A double V has a row for a broad root face, a double U takes 30 itself and a double J
    /// not. A square end of 6 by 13 takes a gap of 6 to 8 from one side and at most 3 from both; 2 thick has no row by 13.
    #[test]
    fn a_groove_welded_from_both_sides_has_its_own_row_w70() {
        let both = |groove: &str, t: f64, broad: bool, process: Option<&str>| Row::of_both(groove, t, broad, process).unwrap();
        assert!(both("v", 30.0, false, None).takes(30.0) && !Row::of("v", false, 30.0, None).unwrap().takes(30.0));
        assert_eq!([Some("141"), Some("135"), None].map(|p| both("v", 30.0, false, p).angle), [None, Some([40.0, 60.0]), Some([40.0, 60.0])]);
        assert_eq!([false, true].map(|broad| both("x", 20.0, broad, None).root_face), [Some([0.0, 2.0]), Some([2.0, 6.0])]);
        assert_eq!(["uu", "jj"].map(|groove| both(groove, 30.0, false, None).takes(30.0)), [true, false]);
        assert_eq!(both("j", 20.0, false, None).root_face.map(mm_in_words), Some("at least 2.00 mm".to_owned()));
        assert_eq!(Row::of("square", false, 6.0, Some("135")).unwrap().gap, [6.0, 8.0]);
        assert_eq!(both("square", 6.0, false, Some("135")).gap, [0.0, 3.0]);
        assert!(Row::of("square", false, 2.0, Some("135")).is_none());
        // (each process by the ref. it stands in, whatever the thickness)
        let refs = [(6.0, "111"), (3.5, "135"), (3.5, "141"), (6.0, "141")].map(|(t, p)| Row::of("square", false, t, Some(p)).unwrap().source);
        assert!(refs.iter().zip(["1.2.1", "1.2.2", "1.2.1", "1.2.2"]).all(|(source, own)| source.ends_with(own)), "{refs:?}");
        assert_eq!(Row::of("square", false, 10.0, None).unwrap().plates_in_words(), "at most 8.00 mm");
    }

    /// Beam welds, ISO 9692-1:2004 refs 1.2.2, 1.2.3, 1.3 and 2.1: square ends by laser take 15 thick and a gap of 1 from one
    /// side, no gap from both; by electron beam a row on a backing alone, up to 100; a V by laser over 8 to 12 thick, 6 to 8
    /// degrees, so one of 60 is off.
    #[test]
    fn a_beam_weld_is_held_against_its_own_row_n5() {
        let off = |process: &str, groove: &str, root: &str, both_sides: bool, read: Prepared| {
            let (weld_type, process) = ("butt".into(), Some(process.into()));
            let s = WeldSettings { weld_type, process, groove: groove.into(), root: root.into(), both_sides, ..WeldSettings::default() };
            read.off_its_row(&s).map(|told| (told.source.to_string(), told.found.iter().map(|f| (f.what, f.value)).collect::<Vec<_>>()))
        };
        let apart = |t: f64, foot: f64| Prepared { cut: ChannelCut { foot, ..ChannelCut::default() }, ..Prepared::shut(Some(t)) };
        let row = |of: &str, found: Vec<(Looked, f64)>| Some((format!("ISO 9692-1:2004, {of}"), found));
        assert_eq!(off("52", "square", "as_welded", false, apart(15.0, 1.0)), None);
        let both = vec![(Looked::PlateThickness, 16.0), (Looked::RootGap, 1.5)];
        assert_eq!(off("521", "square", "as_welded", false, apart(16.0, 1.5)), row("Table 1, ref. 1.2.2", both));
        assert_eq!(off("52", "square", "as_welded", true, apart(15.0, 0.5)), row("Table 2, ref. 2.1", vec![(Looked::RootGap, 0.5)]));
        assert_eq!(off("51", "square", "as_welded", false, apart(120.0, 0.0)), None);
        let thick = row("Table 1, ref. 1.2.3", vec![(Looked::PlateThickness, 120.0)]);
        assert_eq!(off("51", "square", BACKING_ROOTS[0], false, apart(120.0, 0.0)), thick);
        let lean = WallCut { lean: 30.0_f64.to_radians(), depth: 9.0, turns: false };
        let wide = Prepared { cut: ChannelCut { walls: [lean; 2], ..ChannelCut::default() }, ..Prepared::shut(Some(10.0)) };
        assert_eq!(off("52", "v", "as_welded", false, wide), row("Table 1, ref. 1.3", vec![(Looked::GrooveAngle, 60.0)]));
    }

    /// AWS D1.1:2025, a V of 70 degrees where the symbol asks 62: plates take 57 to 72 (Figure 7.3), tubes butted from one
    /// side with no backing 57 to 67 (Table 10.13). Not TIG, which has no row there, nor from both sides, nor on a strip.
    #[test]
    fn a_tube_s_groove_has_its_own_tolerance_w70() {
        let lean = WallCut { lean: 35.0_f64.to_radians(), depth: 8.0, turns: false };
        let read = Prepared { cut: ChannelCut { walls: [lean; 2], foot: 2.0, ..ChannelCut::default() }, ..Prepared::shut(Some(10.0)) };
        let told = |tube: bool, process: &str, root: &str, both_sides: bool| {
            let arrow_side = SideByHand { angle_deg: Some(Some(62.0)), ..SideByHand::default() };
            let s = WeldSettings {
                weld_type: "butt".into(),
                symbol_standard: "aws_a2_4_2020".into(),
                process: Some(process.into()),
                root: root.into(),
                both_sides,
                symbol_by_hand: Some(SymbolByHand { arrow_side, ..SymbolByHand::default() }),
                ..WeldSettings::default()
            };
            read.told(&s, tube, false).map(|told| (told.source, told.found.iter().map(|f| (f.what, f.value, f.past)).collect::<Vec<_>>()))
        };
        let past = Some(("AWS D1.1:2025 10.23.2.1, Table 10.13", vec![(Looked::GrooveAngle, 70.0, 67.0)]));
        assert_eq!([told(true, "135", "as_welded", false), told(true, "111", "as_welded", false)], [past.clone(), past]);
        assert_eq!(told(false, "135", "as_welded", false), None);
        assert_eq!(told(true, "141", "as_welded", false), None);
        assert_eq!(told(true, "135", "as_welded", true), None);
        assert_eq!(told(true, "135", BACKING_ROOTS[0], false), None);
    }
}
