//! A weld over the whole area where two parts lie against each other, made without a bead: friction,
//! flash, upset and diffusion welding, cladding (ISO/TR 25901-1:2016 2.1.4.4, ISO 17659 Figure 17).
//!
//! # The geometry
//!
//! The parts are only read. Where a face of each lies on one surface, the two turned to each other
//! ([`contacts`]), the weld is a thin layer over exactly the area both cover, [`MARK_HEIGHT`] into
//! each part: the one face thickened to both sides, met with the other thickened to a little more
//! ([`WIDER`]), so the layer's skins come from one face alone and its outline from both. It lies inside
//! the parts, as a spot's nugget does. A pair of faces the kernel refuses is left out and told.
//!
//! What shows from outside is the line round its rim: the layer's sides moved out by
//! [`MARK_HEIGHT`], less the parts. It is as high off the parts as a butt weld's seam mark, and
//! nothing of it is left where the rim lies in a part.

use cad_geom::about_line::{lean, off_line, same_line};
use solidcraft_geom::{Aabb3, PlaneGeom as _, Vec3Geom as _};
use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::{Body, BoolOp, FaceSurface, KernelError, PointClass, face_surface, same_exact_surface, same_surface};

use crate::weld_groove::MARK_HEIGHT;

/// How far the second part's face is thickened to each side: past the layer's skins across the widest gap. Flat faces
/// stand up to 0.05 mm apart; a pin lying against its bore's wall up to twice that on the far side, where the radii and
/// the axes each differ by so much (0.2 + 0.1 mm).
const WIDER: f64 = 2.0 * MARK_HEIGHT;

/// The same for a face too tight to be thickened so far (a round of a radius under [`WIDER`]): past the skins across a
/// gap between flat faces.
const TIGHT: f64 = 1.4 * MARK_HEIGHT;

/// Why a weld over a contact area is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum InterfaceRefusal {
    /// No face of the one part lies against a face of the other.
    #[error("the parts do not lie against each other: this weld joins the whole area where a face of each touches the other. Close the gap first")]
    Apart,
    /// A kernel call on a body failed.
    #[error(transparent)]
    Kernel(#[from] KernelError),
}

type Result<T> = std::result::Result<T, InterfaceRefusal>;

/// A weld over a contact area, built.
#[derive(Debug)]
pub struct Interface {
    /// The layers with their rim lines, one body for each area apart from the others.
    pub bodies: Vec<Body>,
    /// Why the line round some rim is not there, in the kernel's words.
    pub no_rim: Option<String>,
    /// The pairs of faces, as asked, over which the kernel refused the layer: not welded there.
    pub left_out: Vec<[usize; 2]>,
    /// No line stands outside the parts anywhere.
    pub hidden: bool,
    /// The layer stands out of the back of a part thinner than [`MARK_HEIGHT`].
    pub proud: bool,
}

/// The box `a` and `b` share, `room` wider on every side; none where they stand farther apart.
fn shared(a: &Aabb3, b: &Aabb3, room: f64) -> Option<Aabb3> {
    let room = Vec3::new(room, room, room);
    let both = Aabb3 { min: a.min.max(b.min) - room, max: a.max.min(b.max) + room };
    (!both.is_empty()).then_some(both)
}

/// Whether face `f` of `body` bulges out of its material, as a shaft's skin does and a bore's wall does not.
fn bulges(body: &Body, f: usize) -> Option<bool> {
    let [most, least] = body.face_principal_curvatures_at(f, body.point_inside_face(f).ok()?).ok()??;
    Some(most > -least)
}

/// The faces of `a` and of `b` that lie on one surface within `reach`, turned to each other, where
/// their boxes meet. Whether they share any area is not asked here ([`interface`]).
// shortcut: two freeform faces are one surface where their nets are the same (one part cut by the other);
// measure one to the other when parts fitted to each other some other way are welded
pub fn contacts(a: &Body, b: &Body, reach: f64) -> Vec<[usize; 2]> {
    let (Some(of_a), Some(of_b)) = (a.face_boxes(), b.face_boxes()) else { return Vec::new() };
    let mut found = Vec::new();
    let mut on_b: Vec<Option<Option<FaceSurface>>> = vec![None; of_b.len()];
    for (f, box_a) in of_a.iter().enumerate() {
        let near: Vec<(usize, Aabb3)> = of_b.iter().enumerate().filter_map(|(g, box_b)| Some((g, shared(box_a, box_b, reach)?))).collect();
        if near.is_empty() {
            continue;
        }
        let one = face_surface(a, f);
        for (g, region) in near {
            let Some(read) = on_b.get_mut(g) else { continue };
            let one_surface = match (&one, &*read.get_or_insert_with(|| face_surface(b, g))) {
                // (two plates side by side have their tops on one plane, turned the same way)
                (Some(FaceSurface::Plane { normal: n, .. }), Some(FaceSurface::Plane { normal: m, .. })) if (n.vec() + m.vec()).len() > 1.0 => false,
                // (nor are the skins of two equal bars end to end, both bulging out)
                (Some(p), Some(q)) => {
                    let round = matches!(p, FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. } | FaceSurface::Sphere { .. });
                    same_surface(p, q, reach, &region) && !(round && bulges(a, f).is_some_and(|out| bulges(b, g) == Some(out)))
                }
                (None, None) => a.face_exact(f).zip(b.face_exact(g)).is_some_and(|(p, q)| same_exact_surface(&p, &q, reach)),
                _ => false,
            };
            if one_surface {
                found.push([f, g]);
            }
        }
    }
    found
}

/// Face `face` of `part` as a sheet, thickened by `each` to either side.
fn layer(part: &Body, face: usize, each: f64) -> Result<Body> {
    let sheet = solidcraft_kernel::copy_faces(part, &[part.point_inside_face(face)?])?;
    Ok(solidcraft_kernel::thicken(&sheet, 2.0 * each, true)?)
}

/// The layers over the area that face `f` of `a` and face `g` of `b` both cover, each apart from the
/// others; none where they share no area.
fn areas(a: &Body, b: &Body, [f, g]: [usize; 2]) -> Result<Vec<Body>> {
    let (on_a, on_b) = (layer(a, f, MARK_HEIGHT)?, layer(b, g, WIDER).or_else(|_| layer(b, g, TIGHT))?);
    match solidcraft_kernel::boolean(&on_a, &on_b, BoolOp::Intersect) {
        Ok(Some(both)) => Ok(both.lumps()?),
        Ok(None) => Ok(Vec::new()),
        // (side by side: nothing to weld is lost)
        Err(_) if solidcraft_kernel::interiors_disjoint(&on_a, &on_b) == Some(true) => Ok(Vec::new()),
        Err(why) => Err(why.into()),
    }
}

/// A point inside each side of `area`, a layer over face `face` of `part`, and inside each of its skins.
fn sides_and_skins(area: &Body, part: &Body, face: usize) -> Result<[Vec<Vec3>; 2]> {
    let (mut sides, mut skins) = (Vec::new(), Vec::new());
    for f in 0..area.face_count() {
        // a point of the layer's skins is the whole height off the face, one inside a side of it less
        let p = area.point_inside_face(f)?;
        let off = part.closest_to_point(&[face], &[], [p.x, p.y, p.z])?;
        if off.is_some_and(|c| c.distance < 0.99 * MARK_HEIGHT) { sides.push(p) } else { skins.push(p) }
    }
    Ok([sides, skins])
}

/// `area`, a layer with `sides`, with those moved out by [`MARK_HEIGHT`], where it is a whole disc or a whole ring: between
/// two planes square to one axis and one or two cylinders about it (a shaft in its bore, bars end to end). Drawn anew: the
/// kernel's offset of faces takes most of the weld's time there (W213). `None` for any other layer.
fn grown_round(area: &Body, sides: &[Vec3]) -> Result<Option<Body>> {
    // (how far apart two readings of one face lie)
    const SAME: f64 = 1e-7;
    let Some(surfaces) = (0..area.face_count()).map(|f| face_surface(area, f)).collect::<Option<Vec<_>>>() else { return Ok(None) };
    let axis = surfaces.iter().find_map(|s| if let FaceSurface::Cylinder { origin, axis, .. } = s { Some((*origin, axis.vec())) } else { None });
    let Some((o, a)) = axis else { return Ok(None) };
    let (level, off) = (|p: Vec3| lean(p - o, a), |p: Vec3| off_line(p, o, a).len());
    let (mut levels, mut radii): (Vec<f64>, Vec<f64>) = (Vec::new(), Vec::new());
    for surface in &surfaces {
        // (the line it lies square to or round: the axis)
        let (read, line, found) = match surface {
            FaceSurface::Plane { normal, point } => (&mut levels, (o, normal.vec()), level(*point)),
            FaceSurface::Cylinder { origin, axis, radius } => (&mut radii, (*origin, axis.vec()), *radius),
            _ => return Ok(None),
        };
        if !same_line(line, (o, a), SAME, SAME) {
            return Ok(None);
        }
        // (a round face may be in pieces)
        if !read.iter().any(|known| (known - found).abs() <= SAME) {
            read.push(found);
        }
    }
    levels.sort_by(f64::total_cmp);
    radii.sort_by(f64::total_cmp);
    let (&[low, high], &[.., outer]) = (&levels[..], &radii[..]) else { return Ok(None) };
    let inner = match radii[..] {
        [_] => 0.0,
        [inner, _] => inner,
        _ => return Ok(None),
    };
    // bounded by those faces alone, it is the whole disc or ring where it is as large
    let whole = std::f64::consts::PI * (outer * outer - inner * inner) * (high - low);
    if area.volume_at(1e-9).is_none_or(|volume| (volume - whole).abs() > 1e-6 * whole) {
        return Ok(None);
    }
    // (a point inside a side lies on that face alone)
    let on = |read: &dyn Fn(Vec3) -> f64, face: f64| if sides.iter().any(|p| (read(*p) - face).abs() <= 1e-5) { MARK_HEIGHT } else { 0.0 };
    let (low, high, outer) = (low - on(&level, low), high + on(&level, high), outer + on(&off, outer));
    let base = o + a * low;
    if inner == 0.0 {
        return Ok(Some(solidcraft_kernel::cylinder(base, a, outer, high - low)?));
    }
    let inner = inner - on(&off, inner);
    let Some(plane) = Plane::from_normal(base, a).filter(|_| inner > SAME) else { return Ok(None) };
    let circle = |radius: f64| Loop2::circle(Vec2::new(0.0, 0.0), radius);
    let ring = Region2 { outer: circle(outer), holes: vec![circle(inner)] };
    Ok(Some(solidcraft_kernel::extrude_planar_regions(&plane, &[ring], 0.0, high - low)?))
}

/// What of the line round `area`, a layer with `sides`, lies outside `parts`; none where the rim lies in
/// them all round, or the contact has none (a ball in its socket).
fn rim(area: &Body, sides: &[Vec3], parts: &[&Body]) -> Result<Option<Body>> {
    if sides.is_empty() {
        return Ok(None);
    }
    let mut line = Some(match grown_round(area, sides)? {
        Some(grown) => grown,
        None => solidcraft_kernel::offset_faces(area, sides, MARK_HEIGHT)?,
    });
    for part in parts {
        let Some(left) = &line else { break };
        if shared(&left.exact_bounds()?, &part.exact_bounds()?, 0.0).is_some() {
            line = solidcraft_kernel::boolean(left, part, BoolOp::Cut)?;
        }
    }
    Ok(line)
}

/// The weld over the area where the `faces` (`[of a, of b]`, as [`contacts`] finds them) of `a` and `b`
/// lie on each other, and the line round it outside `parts` (both of them, and any other part that may
/// stand in its way).
///
/// # Errors
/// [`InterfaceRefusal::Apart`] where none of them shares any area, the kernel's first refusal where it
/// lays the weld on none. A pair it refuses beside one it takes is left out and told
/// ([`Interface::left_out`]), as is a rim line ([`Interface::no_rim`]).
// shortcut: a sheet thinner than MARK_HEIGHT has the layer stand out at its back, told as `proud`; meet it with the parts when
// such foils are to be drawn true
pub fn interface(a: &Body, b: &Body, faces: &[[usize; 2]], parts: &[&Body]) -> Result<Interface> {
    let (mut laid, mut lines, mut no_rim) = (Vec::new(), Vec::new(), None);
    let (mut left_out, mut refused, mut proud) = (Vec::new(), None, false);
    for &pair in faces {
        let over = match areas(a, b, pair) {
            Ok(over) => over,
            Err(why) => {
                left_out.push(pair);
                refused = refused.or(Some(why));
                continue;
            }
        };
        for area in over {
            let line = sides_and_skins(&area, a, pair[0]).and_then(|[sides, skins]| {
                let outside = |p: &Vec3| parts.iter().all(|part| matches!(part.classify_point(*p), Ok(PointClass::Outside)));
                proud |= skins.iter().any(outside);
                rim(&area, &sides, parts)
            });
            match line {
                Ok(line) => lines.extend(line),
                Err(why) => no_rim = Some(why.to_string()),
            }
            laid.push(area);
        }
    }
    if laid.is_empty() {
        return Err(refused.unwrap_or(InterfaceRefusal::Apart));
    }
    let hidden = lines.is_empty();
    laid.extend(lines);
    // (a line and its layer that do not join are drawn beside each other: the same place, the same metal)
    let bodies = match solidcraft_kernel::union_all(&laid.iter().collect::<Vec<_>>()) {
        Ok(one) => one.lumps()?,
        Err(_) => laid,
    };
    Ok(Interface { bodies, no_rim, left_out, hidden, proud })
}

#[cfg(test)]
#[path = "weld_interface_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
