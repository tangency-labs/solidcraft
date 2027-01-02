//! The directions the numbered pieces of a face are counted along (#38805).
//!
//! Pieces nothing else tells apart are numbered along the longest axis of their centres' spread
//! ([`crate::naming::along_spread`]). A change of a dimension can make another axis the longest, and
//! `#2` then named another piece. So once a feature refers to such a piece, the feature that numbered
//! it keeps the directions it counted along ([`crate::Feature::piece_axes`]). The way two or three
//! flat faces of the body pointed is kept with them: a sketch put on another plane or a Move turns
//! those faces and the count alike. A wall that tilts by itself turns nothing.
//!
//! The pieces of a round wall can be numbered in order round it instead (`history_names::in_wall_order`).
//! Once a feature refers to one numbered by place, the wall stays numbered so: its entry says it, on a
//! body without two such flat faces as well (a disc), where it has no faces and turns nothing.

use std::collections::BTreeMap;

use cad_values::Vec3;

use crate::walk::{Geo, Walk};
use crate::{Feature, ModelBody};

/// How the pieces of one name are counted.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PieceAxis {
    /// The name the pieces share, without their number.
    pub pieces: String,
    /// The direction the pieces were counted along when this was read, then the one that decides
    /// where they lie level along it.
    pub along: [[f64; 3]; 2],
    /// Flat faces of the body with their outward normals at that time: two that are not parallel,
    /// and a third off the plane of those two where the body has one. None for a round wall of a body
    /// without two such faces: its pieces are counted along their spread.
    pub faces: Vec<(String, [f64; 3])>,
}

impl PieceAxis {
    /// The entry on a copy of the feature that holds it: the copy's pieces are counted as the
    /// original's are, so names copied with it find them.
    pub fn remap(&mut self, ids: &BTreeMap<u64, u64>, bodies: &BTreeMap<String, String>) {
        for name in std::iter::once(&mut self.pieces).chain(self.faces.iter_mut().map(|(name, _)| name)) {
            *name = crate::remap_topology(name, ids, bodies);
        }
    }
}

/// Two normals count as not parallel, and a third as off their plane, from this sine on (6 degrees).
const LEAST_SINE: f64 = 0.1;

/// Two normals are the same when no coordinate differs by more than this.
const SAME: f64 = 1e-9;

/// Coordinates of a unit direction this near a whole number are that number: far above the rounding
/// of a turn, far below any angle a design means. A body square to the world axes then compares its
/// pieces' own coordinates.
const WHOLE: f64 = 1e-12;

fn whole(d: [f64; 3]) -> [f64; 3] {
    d.map(|v| if (v - v.round()).abs() <= WHOLE { v.round() } else { v })
}

fn same(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(&b).all(|(a, b)| (a - b).abs() <= SAME)
}

/// `d` in `frame`.
fn held(frame: [[f64; 3]; 3], d: [f64; 3]) -> [f64; 3] {
    frame.map(|axis| cad_geom::vector::dot(axis, d))
}

fn outward(b: &ModelBody, face: usize) -> Option<[f64; 3]> {
    b.body.face_plane_normal(face).ok().flatten().map(|n| n.value)
}

/// The directions `kept` counts along on `b`, as [`crate::naming::ordered_along`] takes them. `find`
/// gives the face of `b` with a name. `None` where `b` lies in another way than it did and its faces
/// don't say how it was turned.
pub(crate) fn directions(kept: &PieceAxis, b: &ModelBody, find: &dyn Fn(&str) -> Option<usize>) -> Option<[[f64; 3]; 3]> {
    let now: Vec<Option<[f64; 3]>> = kept.faces.iter().map(|(name, _)| outward(b, find(name)?)).collect();
    let [first, second] = turned(kept, &now).or_else(|| {
        // Walls that tilted or went away: the body itself lies as it did while one face does.
        let stands = kept.faces.iter().zip(&now).any(|((_, then), now)| now.is_some_and(|now| same(*then, now)));
        stands.then_some(kept.along)
    })?;
    Some([first, second, cad_geom::vector::cross(first, second)])
}

/// The directions of `kept` turned as its faces were, when all of them are there (`now`) and lie to
/// each other as they did.
fn turned(kept: &PieceAxis, now: &[Option<[f64; 3]>]) -> Option<[[f64; 3]; 2]> {
    let then: Vec<[f64; 3]> = kept.faces.iter().map(|(_, normal)| *normal).collect();
    let now: Vec<[f64; 3]> = now.iter().copied().collect::<Option<_>>()?;
    let ([then_x, then_xy, ..], [now_x, now_xy, ..]) = (then.as_slice(), now.as_slice()) else { return None };
    let (before, after) = (cad_geom::frame::frame(*then_x, *then_xy)?, cad_geom::frame::frame(*now_x, *now_xy)?);
    if !then.iter().zip(&now).all(|(then, now)| same(held(before, *then), held(after, *now))) {
        return None;
    }
    let [x, y, z] = after;
    Some(kept.along.map(|d| {
        let d = held(before, d);
        whole([0, 1, 2].map(|k| cad_geom::vector::dot([x[k], y[k], z[k]], d)))
    }))
}

/// Whether a face of `b` is named `pieces` and a number, and not in order round its wall: such a
/// number follows no direction.
pub fn has_numbered_pieces(b: &ModelBody, pieces: &str) -> bool {
    let names = crate::naming::names(b);
    let in_order = |i: usize| names.info.get(i).is_some_and(|info| info.placed.is_some());
    names.faces.iter().enumerate().any(|(i, name)| number_of(name, pieces).is_some() && !in_order(i))
}

/// The number of the piece `name` among those named `pieces`.
fn number_of(name: &str, pieces: &str) -> Option<u32> {
    name.strip_prefix(pieces)?.strip_prefix('#')?.parse().ok()
}

/// How `b`, as the feature that numbered them left it, counts its faces named `pieces` and a number.
/// `None` when it has no two of them, when their numbers do not follow one world axis, or when the body
/// has no two flat faces that are not parallel, unless they are pieces of a round wall: then the entry
/// has no faces.
pub fn counted_along(b: &ModelBody, pieces: &str) -> Option<PieceAxis> {
    // A body put into its component's place has the numbers it was given before that.
    let mut b = b;
    while let Some(source) = b.names.copied() {
        b = source;
    }
    let names = crate::naming::face_names(b);
    let mut numbered: Vec<(u32, usize)> = names.iter().enumerate().filter_map(|(i, name)| Some((number_of(name, pieces)?, i))).collect();
    if numbered.len() < 2 {
        return None;
    }
    numbered.sort_unstable();
    // The oldest features' faces, whole ones: the least likely to go in a later change.
    let mut flat: Vec<(u64, &str, usize)> = names
        .iter()
        .enumerate()
        .filter(|(_, name)| !name.contains('#'))
        .filter_map(|(i, name)| Some((crate::persistent_name::made_by(name)?, name.as_str(), i)))
        .collect();
    flat.sort_unstable();
    let mut flat = flat.into_iter().filter_map(|(_, name, i)| Some((name.to_string(), outward(b, i)?)));
    let mut facing = || {
        let first = flat.next()?;
        // The faces after the second that were passed over are parallel to the first: none is a third.
        let second = flat.find(|(_, n)| cad_geom::vector::length(cad_geom::vector::cross(first.1, *n)) >= LEAST_SINE)?;
        let [_, _, off] = cad_geom::frame::frame(first.1, second.1)?;
        let third = flat.find(|(_, n)| cad_geom::vector::dot(off, *n).abs() >= LEAST_SINE);
        Some([first, second].into_iter().chain(third).collect())
    };
    let round = || {
        use solidcraft_kernel::FaceSurface::{Cone, Cylinder};
        let on = |(_, i): &(u32, usize)| matches!(solidcraft_kernel::face_surface(&b.body, *i), Some(Cylinder { .. } | Cone { .. }));
        numbered.iter().all(on)
    };
    let faces: Vec<(String, [f64; 3])> = facing().or_else(|| round().then(Vec::new))?;

    let centres = crate::naming::face_centres(b).ok()?;
    let at: Vec<(usize, Vec3)> = numbered.iter().map(|(_, i)| Some((*i, *centres.get(*i)?))).collect::<Option<_>>()?;
    let order: Vec<usize> = at.iter().map(|(i, _)| *i).collect();
    // The axis the rule takes now, else (two spreads alike but for their last bits, in a design
    // opened with the numbers it was saved with) the axis those numbers follow.
    let spread = crate::naming::spread_axes(&at);
    let world = std::iter::once(spread).chain(crate::naming::WORLD_AXES);
    let [x, y, _] = world.into_iter().find(|axes| crate::naming::ordered_along(at.clone(), *axes) == order)?;
    Some(PieceAxis { pieces: pieces.to_string(), along: [x, y], faces })
}

/// A numbered piece a feature refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct NumberedPieces<'a> {
    /// The piece's name without its number.
    pub pieces: &'a str,
    /// The face's name before a later cut told the piece apart by the faces around it: the number
    /// may be from then (`F2:top#2` cut again is `F2:top#[F9:side:l1]#2`).
    pub cut_from: Option<&'a str>,
}

impl<'a> NumberedPieces<'a> {
    /// The names the number may have been given under.
    pub fn names(self) -> impl Iterator<Item = &'a str> {
        self.cut_from.into_iter().chain(std::iter::once(self.pieces))
    }
}

/// The numbered pieces `f` refers to: in its picked faces and edges, the planes and construction
/// references it holds, its sketch's links and the frames an Align goes from and to.
pub fn numbered_pieces_of(f: &Feature) -> Vec<NumberedPieces<'_>> {
    let mut out = Vec::new();
    for name in f.face_names.iter().chain(&f.edge_names) {
        numbered_in(name, &mut out);
    }
    f.kind.walk_geometry(&mut |g| match g {
        Geo::Plane(plane) => plane.walk_names(&mut |name| numbered_in(name, &mut out), 0),
        Geo::Construct(geo) => geo.walk_names(&mut |name| numbered_in(name, &mut out), 0),
        _ => {}
    });
    if let crate::FeatureKind::Sketch { sketch, .. } = &f.kind {
        for link in &sketch.links {
            for name in [&link.face_name, &link.edge_name, &link.vertex_name].into_iter().flatten() {
                numbered_in(name, &mut out);
            }
        }
    }
    if let crate::FeatureKind::Align { from_frame, to_frame, .. } = &f.kind {
        for frame in [from_frame, to_frame].into_iter().flatten() {
            if let crate::AlignFrame::Origin { origin } = frame {
                for name in origin.snap.face_names() {
                    numbered_in(name, &mut out);
                }
            }
        }
    }
    out
}

/// Every piece name inside `name` that ends in a number, without it: `F8:top` in `F8:top#2|F3:end`.
fn numbered_in<'a>(name: &'a str, out: &mut Vec<NumberedPieces<'a>>) {
    for (at, _) in name.match_indices('#') {
        if !name.as_bytes().get(at + 1).is_some_and(u8::is_ascii_digit) {
            continue;
        }
        let Some(before) = name.get(..at) else { continue };
        // Back to where the piece's own name starts: past whole brackets, up to one it stands in
        // or to the separator before it.
        let mut depth = 0usize;
        let start = before.bytes().enumerate().rev().find(|(_, c)| match c {
            b')' | b']' => {
                depth += 1;
                false
            }
            b'(' | b'[' if depth > 0 => {
                depth -= 1;
                false
            }
            b'(' | b'[' => true,
            b'|' | b',' => depth == 0,
            _ => false,
        });
        if let Some(pieces) = before.get(start.map_or(0, |(i, _)| i + 1)..).filter(|pieces| !pieces.is_empty()) {
            out.push(NumberedPieces { pieces, cut_from: crate::piece_names::piece_parts(pieces).map(|(face, _)| face) });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbered_pieces_are_read_out_of_the_names_that_hold_them() {
        let read = |name: &'static str| {
            let mut out = Vec::new();
            numbered_in(name, &mut out);
            out.into_iter().map(|n| n.pieces).collect::<Vec<_>>()
        };
        let corner = "F8:blend(F6:side:l4|F6:top)#[F6:top]";
        assert_eq!(read("F8:blend(F6:side:l4|F6:top)#[F6:top]#2"), [corner]);
        assert_eq!(read("F2:top#1|F8:blend(F6:side:l4|F6:top)#[F6:top]#12~1"), ["F2:top", corner]);
        assert_eq!(read("F9:offset(F2:top#3)#[F2:side:l1,F4:end#2]"), ["F2:top", "F4:end"]);
        assert_eq!(read("F2:top#1#2@F5.3"), ["F2:top", "F2:top#1"]);
        for none in ["", "#2", "F2:top", "F2:top#", "F2:top#[F3:end]", ")#1("] {
            assert!(read(none).iter().all(|p| *p == ")"), "{none}: {:?}", read(none));
        }
    }

    #[test]
    fn a_piece_cut_again_may_have_its_number_from_before_the_cut() {
        let mut out = Vec::new();
        numbered_in("F2:top#[F9:side:l1]#2", &mut out);
        assert_eq!(out, [NumberedPieces { pieces: "F2:top#[F9:side:l1]", cut_from: Some("F2:top") }]);
        assert_eq!(out[0].names().collect::<Vec<_>>(), ["F2:top", "F2:top#[F9:side:l1]"]);
    }

    #[test]
    fn a_face_under_an_offset_plane_and_a_construction_pick_is_read() {
        let on =
            |name: &str| crate::PlaneRef::Face { plane: cad_values::Plane::XY, at: Vec3::ZERO, name: Some(name.into()), anchor: None, centred: true };
        let deep = crate::PlaneRef::Midplane {
            a: Box::new(crate::construct::GeoRef::Plane { plane: on("F2:top#1") }),
            b: Box::new(crate::construct::GeoRef::Edge { at: Vec3::ZERO, name: Some("F2:side:l1|F4:end#2".into()) }),
            old_frame: false,
            other_bisector: false,
        };
        let plane = crate::PlaneRef::Offset { base: Box::new(deep), distance: crate::Expr::from("5 mm") };
        let mut doc = crate::Document::new("Planes");
        let id = doc.add_feature(crate::FeatureKind::ConstructionPlane { plane }, None).unwrap();
        let read: Vec<&str> = numbered_pieces_of(doc.feature(id).unwrap()).iter().map(|n| n.pieces).collect();
        assert_eq!(read, ["F2:top", "F4:end"]);
    }

    #[test]
    fn a_face_under_the_frame_an_align_goes_to_is_read() {
        let at = serde_json::to_value(Vec3::ZERO).unwrap();
        let mut kind: crate::FeatureKind = serde_json::from_value(serde_json::json!({"type": "align", "bodies": [], "from": at, "to": at})).unwrap();
        let crate::FeatureKind::Align { to_frame, .. } = &mut kind else { panic!("{kind:?}") };
        let snap = crate::joints::Snap::FaceCenter { pick: Vec3::ZERO, face: Some("F2:top#2".into()), x: None, mesh_centre: false };
        *to_frame = Some(crate::AlignFrame::Origin { origin: Box::new(crate::joints::JointOrigin::new(0, snap)) });
        let mut doc = crate::Document::new("Align");
        let id = doc.add_feature(kind, None).unwrap();
        let read: Vec<&str> = numbered_pieces_of(doc.feature(id).unwrap()).iter().map(|n| n.pieces).collect();
        assert_eq!(read, ["F2:top"]);
    }

    /// Every feature reads back what it was saved with, a sketch too, which has a reader of its own.
    #[test]
    fn a_sketch_keeps_its_directions_when_the_design_is_read() {
        let mut doc = crate::Document::new("Sketch");
        let plane = crate::PlaneRef::Origin { name: "XY".into() };
        let id = doc.add_feature(crate::FeatureKind::Sketch { plane, sketch: solidcraft_sketch::Sketch::new() }, None).unwrap();
        let kept = vec![along_y(&[X, Y, Z])];
        doc.feature_mut(id).unwrap().piece_axes = kept.clone();
        let read = crate::Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(read.feature(id).unwrap().piece_axes, kept);
    }

    const X: [f64; 3] = [1.0, 0.0, 0.0];
    const Y: [f64; 3] = [0.0, 1.0, 0.0];
    const Z: [f64; 3] = [0.0, 0.0, 1.0];

    /// Pieces counted along y, then z, on a body with the walls `faces`.
    fn along_y(faces: &[[f64; 3]]) -> PieceAxis {
        PieceAxis { pieces: "F2:top".into(), along: [Y, Z], faces: faces.iter().map(|n| (String::new(), *n)).collect() }
    }

    #[test]
    fn the_count_turns_with_a_body_whose_faces_all_turned() {
        // A quarter turn about x and one about z: y goes to z and to -x.
        let [minus_x, minus_y] = [X, Y].map(|d| d.map(|v| -v));
        for (now, along) in [([X, Z, minus_y], [Z, minus_y]), ([Y, minus_x, Z], [minus_x, Z]), ([X, Y, Z], [Y, Z])] {
            assert_eq!(turned(&along_y(&[X, Y, Z]), &now.map(Some)), Some(along));
            assert_eq!(turned(&along_y(&[X, Y]), &[Some(now[0]), Some(now[1])]), Some(along));
        }
    }

    #[test]
    fn a_wall_that_tilts_alone_or_is_gone_turns_nothing() {
        let (sin, cos) = cad_geom::det::sin_cos(0.05);
        // The wall that faced y leans in the plan, then over the edge at its foot: the second keeps
        // its angle to the wall facing x, so only the third face tells.
        for tilted in [[sin, cos, 0.0], [0.0, cos, sin]] {
            assert_eq!(turned(&along_y(&[X, Y, Z]), &[Some(X), Some(tilted), Some(Z)]), None);
        }
        assert_eq!(turned(&along_y(&[X, Y, Z]), &[Some(X), None, Some(Z)]), None);
        // Mirrored: every angle is kept, the turn isn't one.
        assert_eq!(turned(&along_y(&[X, Y, Z]), &[Some(X.map(|v| -v)), Some(Y), Some(Z)]), None);
    }
}
