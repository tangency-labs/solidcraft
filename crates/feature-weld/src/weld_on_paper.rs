//! A fillet weld as a drawing view shows it along its joint (#24180, W52): a strip as wide as its
//! legs look in the view, filled with short arcs on an ISO drawing and with hatching on an AWS one
//! (AWS A2.4:2012 8.3.1.3; ISO 2553:2019 gives no such marks). Where the view looks along the joint
//! it is its section, which also tells which of two unequal legs lies on which part (ISO 2553:2019
//! 4.4.1 and 5.5.1, AWS A2.4:2012 8.2.2). It is worked out from the weld's
//! settings and what its builder told, as a view holds no beads. Which joints a view shows, and
//! where the marks go on a sheet, is the view's.
//!
//! A groove's and an edge weld's strip is as wide as their cap ([`WeldSettings::cap_toes`]), hatched
//! likewise (AWS A2.4:2012 7.4.1.3, 13.6.1.3).
//!
//! shortcut: only a fillet has a section seen along its joint; a groove's when a view draws one.

use cad_geom::prelude::*;
use cad_geom::seam_marks::{SEEN_MM, SeamLook, along_face, corner_section, marks_along, marks_along_curve};
use cad_values::{Region2, Vec2, Vec3};
use solidcraft_geom::gdt::Standard;
use solidcraft_geom::paper::Item;

use crate::symbol_place;
use crate::weld::WeldSettings;
use crate::weld_build::{FACE_HEIGHT, WeldNotice};

/// How far apart the marks are, mm on paper: as the lines of the drawings' own 45 degree hatch
/// (`Pattern::lines_45`), as neither standard gives a spacing.
pub const MARK_SPACING_MM: f64 = 1.0;

/// `p` moved by `by`.
fn off(p: [f64; 3], by: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|k| p[k] + by[k])
}

impl WeldSettings {
    /// How far a fillet's two toes lie off its joint's line, mm, one along each face: `normals` are
    /// the faces' unit normals, the one its first leg lies on first, `air` the way out of the corner
    /// ([`crate::weld_joints::FoundJoint::air`]), and `per_throat` how many times its throat its
    /// legs are there ([`crate::weld_build::fillet_legs_per_throat`]). Its sizes are taken as they
    /// stand: give it the weld as built ([`WeldSettings::as_built`]). `None` for another weld, one
    /// with no size, or a face with no way along it.
    pub fn toes_off(&self, normals: [[f64; 3]; 2], air: [f64; 3], per_throat: f64) -> Option<[[f64; 3]; 2]> {
        if self.weld_type != "fillet" {
            return None;
        }
        let equal = if self.size_by_leg { self.size.get("z").copied() } else { self.size.get("a").map(|a| a * per_throat) };
        let toe = |key: &str, normal: [f64; 3]| {
            let leg = self.size.get(key).copied().or(equal).filter(|leg| leg.is_finite() && *leg > 0.0)?;
            along_face(air.into(), normal.into()).map(|way: Vec3| <[f64; 3]>::from(way * leg))
        };
        Some([toe("z1", normals[0])?, toe("z2", normals[1])?])
    }

    /// How far the two edges of a groove's or an edge weld's cap lie off its joint's line, mm. `across` is the unit way
    /// over the joint along the parts' tops, and `opening` how far along it the metal it lies on starts and ends: the
    /// groove's two edges, or the outer faces of an edge weld's plates. An edge weld's typed width lies on the middle of
    /// that, no wider ([`crate::weld_edge::EdgeNotice::Wider`]). `None` for another weld, or no opening.
    pub fn cap_toes(&self, across: [f64; 3], opening: [f64; 2]) -> Option<[[f64; 3]; 2]> {
        let edge = self.weld_type == "edge";
        if !edge && self.weld_type != "butt" {
            return None;
        }
        let (from, to) = (opening[0].min(opening[1]), opening[0].max(opening[1]));
        let typed = self.size.get("w").copied().filter(|w| edge && *w > 0.0);
        let half = typed.map_or(to - from, |w| w.min(to - from)) / 2.0;
        let middle = (from + to) / 2.0;
        let seen = middle.is_finite() && half.is_finite() && half > 0.0;
        seen.then(|| [middle - half, middle + half].map(|at| across.map(|v| v * at)))
    }

    /// Where a groove in plates `depth` thick opens at their top, its root's middle at 0, for [`Self::cap_toes`]: as its
    /// settings prepare it, for a groove no plate of the model shows. A plate prepared alone lies toward `across`.
    /// `None` for another weld, a flare groove, whose depth is not the plates', or a groove that cannot be cut so.
    pub fn groove_opening(&self, depth: f64) -> Option<[f64; 2]> {
        if self.weld_type != "butt" || self.groove.starts_with("flare") {
            return None;
        }
        let dims = crate::weld_float::groove_dims(&self.groove, depth, &self.groove_asked()).ok()?;
        let one = matches!(self.groove.as_str(), "bevel" | "hy" | "j" | "k" | "jj");
        let square = if one { dims.gap / 2.0 } else { dims.width / 2.0 };
        Some([-square, dims.width - square])
    }

    /// The stretches of its joint, straight along `run`, that are welded on the `other` side or on
    /// the arrow side: its intermittent lengths as `notices` tell they are laid, the ones left out
    /// not; else its From/To; else all of `run`.
    pub fn stretches_built(&self, notices: &[WeldNotice], run: [[f64; 3]; 2], other: bool) -> Vec<[[f64; 3]; 2]> {
        let rows: Vec<_> = notices
            .iter()
            .filter_map(|n| if let WeldNotice::Sections { sections, .. } = n { Some(sections) } else { None })
            .flatten()
            .filter(|length| length.other_side == other)
            .collect();
        if !rows.is_empty() {
            return rows.into_iter().filter(|length| !length.skip).map(|length| length.ends).collect();
        }
        let Some([start, length]) = self.extent else { return vec![run] };
        // (measured from the end the builder told)
        let run = notices.iter().find_map(|n| if let WeldNotice::PathRun { ends } = n { Some(*ends) } else { None }).unwrap_or(run);
        let whole = symbol_place::length(off(run[1], run[0].map(|v| -v)));
        if whole > 0.0 { vec![[start, start + length].map(|mm| symbol_place::at(run, mm / whole))] } else { Vec::new() }
    }

    /// A fillet's section where the view `on_paper` looks along `stretch` of its joint, painted
    /// solid so that it does not read as a cut part: its toes `toes` off the joint's line, its face
    /// flat, or out or in by its height. None where the view does not look along the joint: there it
    /// has marks ([`marks_on_paper`]).
    pub fn section_on_paper(&self, stretch: [[f64; 3]; 2], toes: [[f64; 3]; 2], on_paper: impl Fn([f64; 3]) -> Vec2) -> Option<Item> {
        let [corner, end] = stretch.map(&on_paper);
        if (end - corner).len() > SEEN_MM {
            return None;
        }
        let on = toes.map(|toe| on_paper(off(stretch[0], toe)));
        // (the view looks along the joint, so it shows a leg at its scale)
        let scale = (on[0] - corner).len() / symbol_place::length(toes[0]);
        let height = scale * self.size.get("h").copied().unwrap_or(FACE_HEIGHT);
        // shortcut: halves with a face each are drawn with the first one's, right in the corner and
        // at both toes; draw the two arcs if someone reads the crown off a drawing
        let rise = match self.face.as_str() {
            _ if self.blend_toes => height,
            "convex" => height,
            "concave" => -height,
            _ => 0.0,
        };
        let outer = corner_section(corner, on, rise)?;
        Some(Item::Fill { region: Region2 { outer, holes: Vec::new() } })
    }
}

/// What a drawing of the standard `drawing` marks a weld with.
fn look_on(drawing: Standard) -> SeamLook {
    match drawing {
        Standard::Iso1101_2017Iso5459_2024 => SeamLook::Arcs,
        Standard::AsmeY14_5_2018 => SeamLook::Slanted,
    }
}

/// [`marks_on_paper`] along one stretch of a joint that turns: `course` its places close together from end to end, each
/// with the toes off it there ([`WeldSettings::toes_off`] or [`WeldSettings::cap_toes`], read at that place).
pub fn marks_on_paper_along(
    drawing: Standard,
    course: &[([f64; 3], [[f64; 3]; 2])],
    on_paper: impl Fn([f64; 3]) -> Vec2,
    width_mm: f64,
) -> Vec<Item> {
    let edges: Vec<[Vec2; 2]> = course.iter().map(|(at, toes)| toes.map(|toe| on_paper(off(*at, toe)))).collect();
    marks_along_curve(&edges, MARK_SPACING_MM, look_on(drawing))
        .unwrap_or_default()
        .into_iter()
        .map(|mark| Item::Stroke { path: vec![mark], closed: false, width_mm, pattern: None, layer: None })
        .collect()
}

/// The marks of a fillet along `stretches` of its joint ([`WeldSettings::stretches_built`]), its toes
/// `toes` off it ([`WeldSettings::toes_off`]), as strokes `width_mm` wide: arcs on an ISO drawing,
/// hatching on an American one (ASME, so AWS), whichever standard the weld's own symbol follows.
/// `on_paper` is the view, a point of the model to paper mm at the view's scale: a parallel
/// projection, as a drawing's are. None along a joint the view looks along, or a face it sees edge on.
pub fn marks_on_paper(
    drawing: Standard,
    stretches: &[[[f64; 3]; 2]],
    toes: [[f64; 3]; 2],
    on_paper: impl Fn([f64; 3]) -> Vec2,
    width_mm: f64,
) -> Vec<Item> {
    let look = look_on(drawing);
    stretches
        .iter()
        .filter_map(|&[a, b]| {
            let from = on_paper(a);
            let across = toes.map(|toe| on_paper(off(a, toe)) - from);
            marks_along([from, on_paper(b)], across, MARK_SPACING_MM, look)
        })
        .flatten()
        .map(|mark| Item::Stroke { path: vec![mark], closed: false, width_mm, pattern: None, layer: None })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weld_fillet::PlacedSection;

    const RUN: [[f64; 3]; 2] = [[0.0; 3], [100.0, 0.0, 0.0]];

    /// A fillet a 5 between a floor and a wall at y 0, 100 long along x, and its toes: 5√2 = 7.071
    /// along each.
    fn tee() -> (WeldSettings, [[f64; 3]; 2]) {
        let s = WeldSettings { size: [("a".to_owned(), 5.0)].into(), ..Default::default() };
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let toes = s.toes_off([[0.0, 0.0, 1.0], [0.0, 1.0, 0.0]], [0.0, half, half], std::f64::consts::SQRT_2).unwrap();
        (s, toes)
    }

    /// Seen from above at 1:2 the strip is 50 long and 3.536 wide. Arcs bow 0.4 of that, 1.414, so
    /// they stand at 0 to 48: 49. Two lengths of 20, a third left out, are 10 long each: arcs at 0
    /// to 8, 9 each. An ASME drawing's lines are √2 apart along the joint: from -2 to 7 of them, 10 each. Seen
    /// along the joint there are none.
    #[test]
    fn a_fillet_is_marked_along_its_joint_as_long_as_it_is_laid_w52() {
        let above = |p: [f64; 3]| Vec2::new(p[0] / 2.0, p[1] / 2.0);
        let along = |p: [f64; 3]| Vec2::new(p[1], p[2]);
        let (iso, asme) = (Standard::Iso1101_2017Iso5459_2024, Standard::AsmeY14_5_2018);
        let (s, toes) = tee();
        let leg = 50.0_f64.sqrt();
        assert!((toes[0][1] - leg).abs() < 1e-9 && (toes[1][2] - leg).abs() < 1e-9 && toes[0][2] == 0.0, "{toes:?}");
        assert_eq!(marks_on_paper(iso, &s.stretches_built(&[], RUN, false), toes, above, 0.25).len(), 49);
        assert!(marks_on_paper(iso, &[RUN], toes, along, 0.25).is_empty());

        let length = |number: u32, from: f64, skip: bool| PlacedSection {
            number,
            ends: [[from, 0.0, 0.0], [from + 20.0, 0.0, 0.0]],
            skip,
            other_side: false,
            along: [from, from + 20.0],
        };
        let row = [WeldNotice::Sections { run: RUN, sections: vec![length(1, 0.0, false), length(2, 40.0, true), length(3, 80.0, false)] }];
        let laid = s.stretches_built(&row, RUN, false);
        assert_eq!(laid.len(), 2);
        assert_eq!(marks_on_paper(iso, &laid, toes, above, 0.25).len(), 18);
        assert_eq!(marks_on_paper(asme, &laid, toes, above, 0.25).len(), 20);
    }

    /// Seen along the joint a fillet is its section: legs 7.071 are 25 mm², and a face 1 out over the
    /// 10 between the toes, an arc of radius 13, has 6.720 mm² more, or less where it goes in. Legs 4
    /// on the floor and 8 up the wall lie so on paper. From above it has no section.
    #[test]
    fn a_fillet_seen_along_its_joint_is_its_section_w52() {
        let along = |p: [f64; 3]| Vec2::new(p[1], p[2]);
        let (mut s, toes) = tee();
        for (face, area) in [("flat", 25.0), ("convex", 31.719_7), ("concave", 18.280_3)] {
            s.face = face.into();
            let Some(Item::Fill { region }) = s.section_on_paper(RUN, toes, along) else { panic!("{face}") };
            let got: f64 = region.outer.segs.iter().map(|seg| seg.area_term()).sum();
            assert!((got - area).abs() < 1e-3, "{face}: {got}");
        }
        s.face = "flat".into();
        s.size = [("z1".to_owned(), 4.0), ("z2".to_owned(), 8.0)].into();
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let toes = s.toes_off([[0.0, 0.0, 1.0], [0.0, 1.0, 0.0]], [0.0, half, half], 1.0).unwrap();
        let Some(Item::Fill { region }) = s.section_on_paper(RUN, toes, along) else { panic!("unequal") };
        let ends: Vec<Vec2> = region.outer.segs.iter().map(|seg| seg.end()).collect();
        assert!(ends[0].dist(Vec2::new(4.0, 0.0)) < 1e-9 && ends[1].dist(Vec2::new(0.0, 8.0)) < 1e-9, "{ends:?}");
        assert_eq!(s.section_on_paper(RUN, toes, |p| Vec2::new(p[0], p[1])), None);
    }

    /// A V of 60 degrees with a gap of 2 and a root face of 1 in plates 10 thick opens 2 + 2 x 9 tan 30 = 12.392 wide, a
    /// bevel of 45 degrees 1 on its square plate's side and 1 + 9 = 10 on the other. The V, 100 long, seen from above at
    /// 1:2 is 50 long and 6.196 wide; arcs bow 2.478: 48. An edge weld's cap on plates from -3 to 5 is 8 wide, typed 4 it
    /// is -1 to 3.
    #[test]
    fn a_groove_and_an_edge_weld_are_marked_as_wide_as_their_cap_w52() {
        let groove = |name: &str, angle: f64| WeldSettings {
            weld_type: "butt".into(),
            groove: name.into(),
            root_gap: Some(2.0),
            root_face: Some(1.0),
            angle: Some(angle),
            ..Default::default()
        };
        let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3;
        let v = groove("v", 60.0);
        let open = v.groove_opening(10.0).unwrap();
        assert!(near(open, [-6.196, 6.196]), "{open:?}");
        let bevel = groove("bevel", 45.0).groove_opening(10.0).unwrap();
        assert!(near(bevel, [-1.0, 10.0]), "{bevel:?}");
        let across = [0.0, 1.0, 0.0];
        let toes = v.cap_toes(across, open).unwrap();
        let above = |p: [f64; 3]| Vec2::new(p[0] / 2.0, p[1] / 2.0);
        let iso = Standard::Iso1101_2017Iso5459_2024;
        assert_eq!(marks_on_paper(iso, &[RUN], toes, above, 0.25).len(), 48);
        let course: Vec<_> = (0..=10).map(|k| ([f64::from(k) * 10.0, 0.0, 0.0], toes)).collect();
        assert_eq!(marks_on_paper_along(iso, &course, above, 0.25).len(), 48, "the same along places of the run");
        let mut edge = WeldSettings { weld_type: "edge".into(), ..Default::default() };
        let at = |s: &WeldSettings| s.cap_toes(across, [5.0, -3.0]).map(|toes| toes.map(|toe| toe[1])).unwrap();
        assert!(near(at(&edge), [-3.0, 5.0]));
        edge.size = [("w".to_owned(), 4.0)].into();
        assert!(near(at(&edge), [-1.0, 3.0]));
        edge.size = [("w".to_owned(), 20.0)].into();
        assert!(near(at(&edge), [-3.0, 5.0]), "no wider than the plates");
        assert_eq!(WeldSettings::default().cap_toes(across, [-1.0, 1.0]), None, "a fillet has toes of its own");
    }

    /// From/To starts at the end the builder measured it from: 30 long from 10 off x 100 is 90 to 60.
    #[test]
    fn a_from_to_is_marked_from_the_end_it_is_measured_from_w52() {
        let (mut s, _) = tee();
        s.extent = Some([10.0, 30.0]);
        let told = [WeldNotice::PathRun { ends: [RUN[1], RUN[0]] }];
        let laid = s.stretches_built(&told, RUN, false);
        assert!(matches!(laid.as_slice(), [[a, b]] if (a[0] - 90.0).abs() < 1e-9 && (b[0] - 60.0).abs() < 1e-9), "{laid:?}");
    }
}
