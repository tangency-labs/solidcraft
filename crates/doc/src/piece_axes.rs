//! The directions the numbered pieces of a face are counted along (#38805).
//!
//! Pieces nothing else tells apart are numbered along the longest axis of their centres' spread
//! ([`crate::naming::along_spread`]). A change of a dimension can make another axis the longest, and
//! `#2` then named another piece. So once a feature refers to such a piece, the feature that numbered
//! it keeps the directions it counted along ([`crate::Feature::piece_axes`]). They are held in a frame
//! of two flat faces of the body, by name, so they turn with it: a sketch put on another plane or a
//! Move turns the count too. Where those faces are gone, the pieces are counted as without a record.

use cad_values::Vec3;

use crate::walk::{Geo, Walk};
use crate::{Feature, ModelBody, PlaneRef};

/// How the pieces of one name are counted.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PieceAxis {
    /// The name the pieces share, without their number.
    pub pieces: String,
    /// Two flat faces of the body, not parallel. Their outward normals make the frame: x along the
    /// first, the second in the xy plane.
    pub faces: [String; 2],
    /// The direction the pieces are counted along, then the one that decides where they lie level
    /// along it, in that frame.
    pub along: [[f64; 3]; 2],
}

/// Two normals span the frame when the sine of their angle is at least this (30 degrees).
const LEAST_SINE: f64 = 0.5;

/// Coordinates of a unit direction this near a whole number are that number: far above the rounding
/// of the frame, far below any angle a design means. A body square to the world axes then compares
/// its pieces' own coordinates.
const WHOLE: f64 = 1e-12;

fn whole(d: [f64; 3]) -> [f64; 3] {
    d.map(|v| if (v - v.round()).abs() <= WHOLE { v.round() } else { v })
}

fn outward(b: &ModelBody, face: usize) -> Option<[f64; 3]> {
    b.body.face_plane_normal(face).ok().flatten().map(|n| n.value)
}

/// The directions `kept` counts along on `b`, as [`crate::naming::ordered_along`] takes them. `find`
/// gives the face of `b` with a name.
pub(crate) fn directions(kept: &PieceAxis, b: &ModelBody, find: &dyn Fn(&str) -> Option<usize>) -> Option<[[f64; 3]; 3]> {
    let [x, xy] = &kept.faces;
    let [x, y, z] = cad_geom::frame::frame(outward(b, find(x)?)?, outward(b, find(xy)?)?)?;
    let world = |d: [f64; 3]| whole([0, 1, 2].map(|k| cad_geom::vector::dot([x[k], y[k], z[k]], d)));
    let [first, second] = kept.along.map(world);
    Some([first, second, cad_geom::vector::cross(first, second)])
}

/// Whether a face of `b` is named `pieces` and a number.
pub fn has_numbered_pieces(b: &ModelBody, pieces: &str) -> bool {
    crate::naming::face_names(b).iter().any(|name| number_of(name, pieces).is_some())
}

/// The number of the piece `name` among those named `pieces`.
fn number_of(name: &str, pieces: &str) -> Option<u32> {
    name.strip_prefix(pieces)?.strip_prefix('#')?.parse().ok()
}

/// How `b`, as the feature that numbered them left it, counts its faces named `pieces` and a number.
/// `None` when it has no two of them, when their numbers do not follow one world axis, or when the body
/// has no two flat faces to hold the directions in.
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
    let mut flat = flat.into_iter().filter_map(|(_, name, i)| Some((name, outward(b, i)?)));
    let (first, normal) = flat.next()?;
    let (second, other) = flat.find(|(_, n)| cad_geom::vector::length(cad_geom::vector::cross(normal, *n)) >= LEAST_SINE)?;
    let frame = cad_geom::frame::frame(normal, other)?;

    let centres = crate::naming::face_centres(b).ok()?;
    let at: Vec<(usize, Vec3)> = numbered.iter().map(|(_, i)| Some((*i, *centres.get(*i)?))).collect::<Option<_>>()?;
    let order: Vec<usize> = at.iter().map(|(i, _)| *i).collect();
    // The axis the rule takes now, else (two spreads alike but for their last bits, in a design
    // opened with the numbers it was saved with) the axis those numbers follow.
    let spread = crate::naming::spread_axes(&at);
    let world = std::iter::once(spread).chain(crate::naming::WORLD_AXES);
    let [x, y, _] = world.into_iter().find(|axes| crate::naming::ordered_along(at.clone(), *axes) == order)?;
    let held = |d: [f64; 3]| whole(frame.map(|axis| cad_geom::vector::dot(axis, d)));
    Some(PieceAxis { pieces: pieces.to_string(), faces: [first.to_string(), second.to_string()], along: [held(x), held(y)] })
}

/// The names, without their number, of the numbered pieces `f` refers to: in its picked faces and
/// edges, the faces its planes lie on and its sketch's links.
pub fn numbered_pieces_of(f: &Feature) -> Vec<&str> {
    let mut out = Vec::new();
    for name in f.face_names.iter().chain(&f.edge_names) {
        numbered_in(name, &mut out);
    }
    f.kind.walk_geometry(&mut |g| {
        if let Geo::Plane(PlaneRef::Face { name: Some(name), .. }) = g {
            numbered_in(name, &mut out);
        }
    });
    if let crate::FeatureKind::Sketch { sketch, .. } = &f.kind {
        for link in &sketch.links {
            for name in [&link.face_name, &link.edge_name, &link.vertex_name].into_iter().flatten() {
                numbered_in(name, &mut out);
            }
        }
    }
    out
}

/// Every piece name inside `name` that ends in a number, without it: `F8:top` in `F8:top#2|F3:end`.
fn numbered_in<'a>(name: &'a str, out: &mut Vec<&'a str>) {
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
        out.extend(before.get(start.map_or(0, |(i, _)| i + 1)..).filter(|piece| !piece.is_empty()));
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
            out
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
}
