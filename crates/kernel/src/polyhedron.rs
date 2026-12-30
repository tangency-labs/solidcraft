//! Convex polyhedra from planes, and the local operations on a body's faces: shell (hollow out
//! with open faces), draft (tilt faces about a neutral plane) and offset faces, which are scx's
//! ([`crate::offset_backend`]). A polyhedron is scx's, built from the corners its planes meet
//! at (vertices are triple-plane intersections) and each plane's ring of them.

use solidcraft_geom::prelude::*;
use solidcraft_math::det::DetMath;

use solidcraft_values::Vec3;

use crate::body::Body;
use crate::{KernelError, Result};

/// A half-space `n · x <= d` (n is the outward unit normal).
#[derive(Clone, Copy, Debug)]
pub struct HalfSpace {
    pub n: Vec3,
    pub d: f64,
}

fn det3(a: Vec3, b: Vec3, c: Vec3) -> f64 {
    a.dot(b.cross(c))
}

/// Vertices, and per half-space with a face its vertex loop (counter-clockwise about the
/// outward normal), of the convex polyhedron bounded by the half-spaces.
fn combinatorics(hs: &[HalfSpace]) -> Result<(Vec<Vec3>, Vec<(usize, Vec<usize>)>)> {
    if hs.len() < 4 || hs.len() > 200 {
        return Err(KernelError::Invalid("a polyhedron needs 4…200 planes".into()));
    }
    let scale = hs.iter().map(|h| h.d.abs()).fold(1.0, f64::max);
    let eps = scale * 1e-9;
    // Vertices: intersections of three planes inside all others.
    let mut verts: Vec<Vec3> = Vec::new();
    for i in 0..hs.len() {
        for j in (i + 1)..hs.len() {
            for k in (j + 1)..hs.len() {
                let (a, b, c) = (hs[i], hs[j], hs[k]);
                let den = det3(a.n, b.n, c.n);
                if den.abs() < 1e-12 {
                    continue;
                }
                let x = (b.n.cross(c.n) * a.d + c.n.cross(a.n) * b.d + a.n.cross(b.n) * c.d) / den;
                if !x.is_finite() || hs.iter().any(|h| h.n.dot(x) > h.d + eps * 10.0) {
                    continue;
                }
                if !verts.iter().any(|v| v.dist(x) < scale * 1e-8) {
                    verts.push(x);
                }
            }
        }
    }
    if verts.len() < 4 {
        return Err(KernelError::Invalid("the planes don't enclose a solid".into()));
    }
    // Faces: the vertices on each plane, ordered counter-clockwise about its outward normal.
    let mut faces_idx: Vec<(usize, Vec<usize>)> = Vec::new();
    for (hi, h) in hs.iter().enumerate() {
        let on: Vec<usize> = (0..verts.len()).filter(|i| verts.get(*i).is_some_and(|v| (h.n.dot(*v) - h.d).abs() < scale * 1e-7)).collect();
        if on.len() < 3 {
            continue;
        }
        let c = on.iter().filter_map(|i| verts.get(*i)).fold(Vec3::ZERO, |a, v| a + *v) / on.len() as f64;
        let u = h.n.any_perp();
        let w = h.n.cross(u);
        let mut ordered = on.clone();
        ordered.sort_by(|a, b| {
            let ang = |i: usize| verts.get(i).map(|v| (*v - c).dot(w).det_atan2((*v - c).dot(u))).unwrap_or(0.0);
            ang(*a).total_cmp(&ang(*b))
        });
        faces_idx.push((hi, ordered));
    }
    Ok((verts, faces_idx))
}

/// The convex polyhedron bounded by the half-spaces.
pub fn convex_polyhedron(hs: &[HalfSpace]) -> Result<Body> {
    convex_polyhedron_sides(hs).map(|(b, _)| b)
}

/// [`convex_polyhedron`], with the half-space each of its faces lies on (an index into `hs`), face
/// by face in the body's face order: a half-space that bounds no face of it has none.
pub(crate) fn convex_polyhedron_sides(hs: &[HalfSpace]) -> Result<(Body, Vec<usize>)> {
    let (verts, faces) = combinatorics(hs)?;
    let corners: Vec<scx_num::vector3d::Point3> = verts.iter().map(|v| crate::scx::point([v.x, v.y, v.z])).collect();
    let rings: Vec<&[usize]> = faces.iter().map(|(_, ring)| ring.as_slice()).collect();
    let made = crate::scx::with_cx(|cx| scx_make::polyhedron(&corners, &rings, cx)).map_err(|e| KernelError::Failed(format!("polyhedron: {e}")))?;
    let held = crate::scx::ScxBody::hold(made.body);
    // The half-space of each face, in the body's face order.
    let sides = held
        .ids()
        .faces
        .iter()
        .map(|id| made.faces.faces.iter().position(|f| f == id).and_then(|k| faces.get(k)).map(|(hi, _)| *hi))
        .collect::<Option<Vec<usize>>>()
        .ok_or_else(|| KernelError::Failed("polyhedron: the solid made has other faces than its planes".into()))?;
    if sides.len() != faces.len() {
        return Err(KernelError::Failed("polyhedron: the solid made has other faces than its planes".into()));
    }
    Ok((Body::of_scx(held), sides))
}

/// Hollow a body: walls of `thickness` inside, open at the faces under `open` (scx's shell).
/// The result's history is over `[b]`: the inner walls are offsets of the faces they line. Each
/// kept planar wall and its inner lining carry the outer and inner shell roles of the face they
/// came from (face certificates: sketches and press-pulls attach to them), and the body keeps
/// the lines its faces were split along on purpose.
pub fn shell(b: &Body, open: &[Vec3], thickness: f64) -> Result<Body> {
    shell_with_walls(b, open, thickness).map(|(made, _)| made)
}

/// [`shell`], with each place where a feature it left solid leaves the wall thicker than asked
/// (#36479): none, as scx refuses a body with a feature whose faces it cannot offset by the wall
/// rather than leave that feature solid.
pub fn shell_with_walls(b: &Body, open: &[Vec3], thickness: f64) -> Result<(Body, Vec<solidcraft_kernel_api::ThickWall>)> {
    let _span = solidcraft_profile::span("kernel", "shell");
    if thickness.is_finite() && thickness > 1e6 {
        return Err(KernelError::Invalid("shell: the thickness must be at most 1000000 mm".into()));
    }
    let made = crate::offset_backend::shell(b, open, thickness)?;
    Ok((made.inherit_split_lines(&[b]).with_shell_planar_sources(b, thickness, open)?, Vec::new()))
}

/// Grow the closed solid `b` by `distance` along its faces' outward normals (negative: shrink it),
/// scx's offset of the whole body: the convex edges are extended until the moved faces meet, or
/// with `round` rounded with `distance` as the radius, so every point of the result's surface is
/// `distance` from the body's.
pub fn offset_solid(b: &Body, distance: f64, round: bool) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "offset_solid");
    b.require_brep("offset")?;
    crate::offset_backend::offset_solid(b, distance, round)
}

/// A tool grown for a cut's clearance: the faces of the closed solid `b` (every face, or the
/// faces at the points `faces`) moved `distance` along their outward normals (negative: in), the
/// faces around them extended or trimmed to meet them. With `round`, each edge between two moved
/// faces that the move opens (convex for a tool grown, concave for one shrunk) is rounded with
/// that radius; a radius equal to the distance makes every point of a moved face's surround the
/// distance from the tool, as a rolling ball. A radius too large for the faces round an edge is
/// the fillet's refusal ([`KernelError::TooLarge`]).
pub fn offset_tool(b: &Body, faces: Option<&[Vec3]>, distance: f64, round: Option<f64>) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "offset_tool");
    b.require_brep("offset")?;
    if !(distance.is_finite() && distance.abs() > 1e-9 && distance.abs() <= 1e6) {
        return Err(KernelError::Invalid("the offset distance must be non-zero and at most 1e6 mm".into()));
    }
    if let Some(r) = round
        && !(r.is_finite() && r > 1e-9 && r <= 1e6)
    {
        return Err(KernelError::Invalid("the rounding radius must be positive and at most 1e6 mm".into()));
    }
    let (grown, moved) = match faces {
        // Every face, rounded by the distance: the rolling offset itself.
        None if round.is_some_and(|r| (r - distance.abs()).abs() <= 1e-9 * r.max(1.0)) => {
            return crate::offset_backend::offset_solid(b, distance, true);
        }
        None => {
            let grown = crate::offset_backend::offset_solid(b, distance, false)?;
            let all = (0..grown.face_count()).collect::<Vec<_>>();
            (grown, all)
        }
        Some(at) => {
            let healed = crate::boolean_record::healed(b)?.with_split_lines(b.splits.clone());
            let mut chosen: Vec<usize> = Vec::new();
            for p in at {
                match healed.nearest_face(*p) {
                    Some((d, f)) if d <= healed.size() * 1e-3 + 1e-6 => {
                        if !chosen.contains(&f) {
                            chosen.push(f);
                        }
                    }
                    _ => {
                        return Err(KernelError::Invalid(format!("no face of the tool at ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z))
                            .at(crate::failure::location::Site::at([p.x, p.y, p.z])));
                    }
                }
            }
            let chosen = crate::offset::with_same_surface(&healed, &chosen);
            let step = crate::offset_backend::offset_faces(&healed, &chosen, distance)?;
            if round.is_none() {
                return Ok(crate::record::after(step, &healed, &crate::record::counts(&[b])));
            }
            // The moved faces, for the rounds: those still made from a chosen face.
            let moved = step
                .history()
                .map(|h| {
                    h.faces
                        .iter()
                        .enumerate()
                        .filter(|(_, f)| {
                            f.origins.iter().any(|o| matches!(o, crate::history::FaceOrigin::Face { operand: 0, face } if chosen.contains(face)))
                        })
                        .map(|(i, _)| i)
                        .collect::<Vec<_>>()
                })
                .ok_or_else(|| KernelError::Failed("offset: which faces moved is not known".into()))?;
            (crate::record::after(step, &healed, &crate::record::counts(&[b])), moved)
        }
    };
    let Some(r) = round else { return Ok(grown) };
    let edges = crate::blend::offset_round_edges(&grown, &moved, distance > 0.0)?;
    if edges.is_empty() {
        return Ok(grown);
    }
    let rounded = crate::blend::fillet(&grown, &edges, r)?;
    Ok(crate::record::after(rounded, &grown, &crate::record::counts(&[b])))
}

/// Tilt the faces near `faces` by `angle` about their line on the neutral plane, so that they
/// lean in (positive angle) going along `pull` (scx's draft). The lines `b`'s faces were split
/// along on purpose stay on the result, as a shell's do.
pub fn draft(
    b: &Body,
    faces: &[Vec3],
    neutral: &solidcraft_values::Plane,
    pull: Vec3,
    angle: f64,
    from: crate::offset_backend::DraftFrom,
) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "draft");
    b.require_brep("draft")?;
    Ok(crate::offset_backend::draft(b, faces, neutral, pull, angle, from)?.inherit_split_lines(&[b]))
}

/// [`draft`] of the faces given by their numbers in `b`'s face order (Parting Draft), handed to
/// scx by id, so the faces drafted are exactly these.
///
/// # Errors
/// A face number past the body's faces; those of [`draft`].
pub fn draft_faces(b: &Body, faces: &[usize], neutral: &solidcraft_values::Plane, pull: Vec3, angle: f64) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "draft");
    b.require_brep("draft")?;
    crate::offset_backend::draft_of(b, crate::offset_backend::Draft::Numbered(faces), neutral, pull, angle, crate::offset_backend::DraftFrom::Face)
}

/// [`offset_faces`] of the faces given by their numbers in `b`'s face order, for a body of several
/// solids that touch: where two of its faces lie on each other, a point names either (main's
/// #41893). `None` where which of the healed body's faces they are is not known.
///
/// # Errors
/// A face number past the body's faces; those of [`offset_faces`].
pub fn offset_faces_numbered(b: &Body, faces: &[usize], distance: f64) -> Result<Option<Body>> {
    use crate::history::FaceOrigin;
    let _span = solidcraft_profile::span("kernel", "offset_faces");
    b.require_brep("offset faces")?;
    if !(distance.is_finite() && distance.abs() <= 1e6) {
        return Err(KernelError::Invalid("the offset distance must be at most 1000000 mm either way".into()));
    }
    if let Some(&face) = faces.iter().find(|&&f| f >= b.face_count()) {
        return Err(KernelError::Invalid(format!("offset faces: no face {}", solidcraft_values::numbering::shown(face))));
    }
    let healed = crate::boolean_record::healed(b)?.with_split_lines(b.splits.clone());
    // The healed body's own faces: with nothing to heal, its history can be the body's own over
    // another one.
    let numbers: Vec<usize> = if healed.same(b) {
        faces.to_vec()
    } else {
        let Some(made) = healed.history() else { return Ok(None) };
        let wanted =
            |origins: &[FaceOrigin]| origins.iter().any(|o| matches!(o, FaceOrigin::Face { operand: 0, face } if faces.contains(face)));
        made.faces.iter().enumerate().filter(|(_, f)| wanted(&f.origins)).map(|(i, _)| i).collect()
    };
    let chosen = crate::offset::with_same_surface(&healed, &numbers);
    let (moved, _) = crate::offset_backend::offset_faces_warned(&healed, &chosen, distance)?;
    offset_carried(b, &healed, moved, &chosen, distance).map(Some)
}

/// Move the faces at the given points along their outward normals by `distance` (negative: into
/// the body), scx's offset of faces: the faces around them are extended or trimmed to meet them.
/// The lines `b`'s faces were split along on purpose stay on the result, as a shell's do.
pub fn offset_faces(b: &Body, at: &[Vec3], distance: f64) -> Result<Body> {
    offset_faces_warned(b, at, distance).map(|(moved, _)| moved)
}

/// [`offset_faces`] for the Offset Face feature: a face the move used up, and an end it didn't
/// reach, are said on the feature (behaviour decision 172).
pub fn offset_faces_said(b: &Body, at: &[Vec3], distance: f64) -> Result<Body> {
    let (moved, warnings) = offset_faces_warned(b, at, distance)?;
    crate::offset_backend::say_offset(b, &moved, &warnings);
    Ok(moved)
}

fn offset_faces_warned(b: &Body, at: &[Vec3], distance: f64) -> Result<(Body, Vec<scx_brep::op::Warning>)> {
    let _span = solidcraft_profile::span("kernel", "offset_faces");
    b.require_brep("offset faces")?;
    if !distance.is_finite() {
        return Err(KernelError::Invalid("the offset distance must be finite".into()));
    }
    if distance.abs() > 1e6 {
        return Err(KernelError::Invalid("the offset distance must be at most 1000000 mm either way".into()));
    }
    let healed = crate::boolean_record::healed(b)?.with_split_lines(b.splits.clone());
    let mut chosen: Vec<usize> = Vec::new();
    let reach = crate::offset_backend::exact_pick_reach(&healed);
    for p in at {
        match healed.face_within(*p, reach)? {
            Some(f) => {
                if !chosen.contains(&f) {
                    chosen.push(f);
                }
            }
            _ => return Err(KernelError::Invalid(format!("no face at {p}"))),
        }
    }
    let chosen = crate::offset::with_same_surface(&healed, &chosen);
    let (moved, warnings) = crate::offset_backend::offset_faces_warned(&healed, &chosen, distance)?;
    crate::offset_backend::one_meant("offset faces", &healed, &chosen, at, &moved, |second| {
        crate::offset_backend::offset_faces(&healed, &[second], distance)
    })?;
    Ok((offset_carried(b, &healed, moved, &chosen, distance)?, warnings))
}

/// `moved`, made from `healed`, `b` healed, by moving its faces `chosen` by `distance`, with what `b`
/// holds: its history over `b`, `b`'s split lines and the rounds extended.
fn offset_carried(b: &Body, healed: &Body, moved: Body, chosen: &[usize], distance: f64) -> Result<Body> {
    let extended = crate::surface_kind::rounds_resized(healed, chosen, &moved)?;
    // Where the moved flat faces lie now: a kept face that comes to lie level with one can't be
    // told from it by its plane, so it is named by nothing.
    let landed: Vec<_> = chosen
        .iter()
        .filter_map(|&face| healed.planar_face(face))
        .filter_map(|p| solidcraft_values::Plane::new(p.origin + p.normal() * distance, p.x, p.y))
        .collect();
    let moved = crate::record::after(moved, healed, &crate::record::counts(&[b])).inherit_split_lines(&[b]).with_unmoved_planar_sources(b, &landed);
    Ok(moved.with_rounds_extended(extended))
}
