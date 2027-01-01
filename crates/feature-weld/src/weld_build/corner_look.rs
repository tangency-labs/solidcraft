//! How a fillet in the corner of two flat faces' planes ([`super::corner_fillet`]) is shaped: the legs its
//! faces hold, its face, its blended toes and its ends, as the weld asks or, where that does not fit, as near
//! as does, told. It was one plain straight bead whatever was asked, without a word (B1-13, B31-8).

use solidcraft_kernel::api::{Plane, Region2, Seg2, Vec2};
use solidcraft_kernel::{Body, Contour, FillOptions, fill_channel};

use super::{
    BLEND_OVERLAP, End, FilletFace, WeldNotice, arr, dot, end_shapes, fillet_faces, fused_section, lengths, lowered_face, straight_section, toe_runs,
    vsub, wants_passes,
};
use crate::weld::WeldSettings;
use crate::weld_float::prism_ended;

/// The looks of the fillet `s` on `parts`.
pub(super) struct Look<'a> {
    pub(super) s: &'a WeldSettings,
    pub(super) parts: &'a [(&'a str, &'a Body)],
}

impl Look<'_> {
    /// The legs `asked`, each no longer than its face reaches from the corner through `root` on its `way`
    /// (the notch between two walls' ends is a sheet deep), equal ones kept equal; and what is told: a leg cut
    /// so, and passes, which are not drawn. A leg on two parts is as asked: over a groove the
    /// groove weld carries it.
    pub(super) fn legs(
        &self,
        faces: [(usize, usize, [f64; 3]); 2],
        root: [f64; 3],
        ways: [[f64; 3]; 2],
        asked: [f64; 2],
    ) -> (Vec<WeldNotice>, [f64; 2]) {
        let mut told = Vec::new();
        told.extend(wants_passes(self.s).then_some(WeldNotice::PassesNotShown));
        let (part, _, _) = faces[0];
        if part != faces[1].0 {
            return (told, asked);
        }
        let (name, body) = self.parts[part];
        let edges = body.edge_faces_and_points();
        let held = |k: usize| {
            let points = edges.iter().filter(|(on, _)| on.iter().any(|&f| f as usize == faces[k].1)).flat_map(|(_, points)| points);
            let reach = points.map(|p| dot(vsub(arr(*p), root), ways[k])).fold(0.0, f64::max);
            if reach > 0.0 { asked[k].min(reach) } else { asked[k] }
        };
        let mut legs = [held(0), held(1)];
        let equal = (asked[0] - asked[1]).abs() < 1e-9;
        if equal {
            legs = [legs[0].min(legs[1]); 2];
        }
        // (equal ones told once; not a cut that reads as the same size)
        let cut = asked.into_iter().zip(legs).take(if equal { 1 } else { 2 }).filter(|(asked, legs)| format!("{asked:.2}") != format!("{legs:.2}"));
        told.extend(cut.map(|(asked, legs)| WeldNotice::LegCapped { part: name.to_owned(), rising: false, asked, legs }));
        (told, legs)
    }

    /// The bead's section between `toes`, the corner at the origin; each toe may run out as far as `room`
    /// holds beside it.
    ///
    /// With a penetration its root is in it, in the legs' place.
    /// shortcut: not under shaped ends, as on a rounded edge ([`super::over_round`]); upgrade when one is asked for.
    pub(super) fn section(&self, toes: [Vec2; 2], room: [&dyn Fn(f64) -> bool; 2], told: &mut Vec<WeldNotice>) -> Option<Region2> {
        let face = self.face(toes, told)?;
        let bare = self.bare(toes, face, room, told)?;
        let Some(&deep) = self.s.size.get("s") else { return Some(bare) };
        let square = end_shapes(self.s) == [End::Square; 2];
        match fused_section(bare.clone(), Vec2::new(0.0, 0.0), toes, face, deep) {
            Ok(fused) if square => Some(fused),
            fused => {
                told.push(fused.err().unwrap_or(WeldNotice::PenetrationNotDrawn));
                Some(bare)
            }
        }
    }

    /// [`Look::section`] with `face`, without a penetration.
    fn bare(&self, toes: [Vec2; 2], face: FilletFace, room: [&dyn Fn(f64) -> bool; 2], told: &mut Vec<WeldNotice>) -> Option<Region2> {
        let with = |run: Option<f64>| straight_section(Vec2::new(0.0, 0.0), toes, face, run);
        if !self.s.blend_toes {
            return with(None);
        }
        let asked = self.s.overlap.unwrap_or(BLEND_OVERLAP);
        let runs = toe_runs::fitted(asked, with, room);
        told.extend(match runs {
            Some(runs) => toe_runs::told(asked, runs),
            None => Some(WeldNotice::Curved("Blended toes: there is no room beside this bead to run them out, they stay sharp.".to_owned())),
        });
        toe_runs::section(toes, runs.unwrap_or([None; 2]), with)
    }

    /// The face asked, as high or as deep as fits between `toes`.
    /// shortcut: one face, not one on each half; upgrade when a corner like this is asked for with two
    fn face(&self, toes: [Vec2; 2], told: &mut Vec<WeldNotice>) -> Option<FilletFace> {
        let (face, second) = fillet_faces(self.s);
        if second.is_some_and(|second| second != face) {
            told.push(WeldNotice::Curved("A face of its own on each half is not drawn in this corner: the first half's is on both.".to_owned()));
        }
        let contour = match face {
            FilletFace::Flat => return Some(face),
            FilletFace::Convex { height } => Contour::Convex { height },
            FilletFace::Concave { depth } => Contour::Concave { depth },
        };
        // (the toe whose turn to the other has the corner on its right goes first, as in `faced_section`)
        let turn = cad_geom::section_path::cross2(toes[0], toes[1], Vec2::ZERO);
        let [left, right] = if turn < 0.0 { toes } else { [toes[1], toes[0]] };
        let wall = |toe: Vec2| [Seg2::Line { a: toe, b: Vec2::new(0.0, 0.0) }];
        let options = FillOptions { run_out: None, face: contour, second_face: None, depth: None };
        let Err(refused) = fill_channel(&wall(left), &wall(right), None, &options).ok()? else { return Some(face) };
        let (low, notice) = lowered_face(contour, &refused.why, refused.fit)?;
        told.extend(notice);
        match low {
            Contour::Convex { height } => Some(FilletFace::Convex { height }),
            Contour::Concave { depth } => Some(FilletFace::Concave { depth }),
            _ => None,
        }
    }

    /// The shapes of a bead's ends at `run`'s two: where they differ, the first is at the end the weld's
    /// lengths start from.
    pub(super) fn ends(&self, run: [[f64; 3]; 2]) -> [End; 2] {
        let [first, last] = end_shapes(self.s);
        let off = |at: [f64; 3], p: [f64; 3]| dot(vsub(at, p), vsub(at, p));
        let turned = first != last && lengths::starts_at(self.s, self.parts, run).is_some_and(|at| off(at, run[1]) < off(at, run[0]));
        if turned { [last, first] } else { [first, last] }
    }

    /// The bead of `section` over `run` along the frame's normal, with `ends`; its ends square, and told, where
    /// the kernel does not shape them.
    pub(super) fn prism(
        &self,
        frame: &Plane,
        section: &Region2,
        toes: [Vec2; 2],
        run: [f64; 2],
        ends: [End; 2],
        told: &mut Vec<WeldNotice>,
    ) -> Option<Body> {
        // out of the corner, square to the line between the toes
        let out = cad_geom::section_points::out_of_corner(toes[0], toes[1]);
        let shaped = prism_ended(frame, section, out, run, ends);
        if shaped.is_err() {
            told.push(WeldNotice::Curved("The ends of this weld could not be shaped here: they are drawn square.".to_owned()));
        }
        shaped.or_else(|_| prism_ended(frame, section, out, run, [End::Square; 2])).ok()
    }
}
