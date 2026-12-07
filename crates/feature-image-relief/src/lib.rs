//! Image relief: a grayscale image raised from a face of a solid, or sunk into it, as a mesh body.
//! A mesh body (a relief's own among them) takes one on the patch of triangles round the image's
//! centre (`on_mesh`).
//!
//! The image's greys are read as asked ([`Tones`]: blur, levels, threshold), and the image is then
//! smoothed to what triangles of the resolution can follow ([`Grey::smoothed`]):
//! a step sharper than a triangle would otherwise come out as spikes wherever the triangles'
//! corners fall. The body is meshed by the kernel's mesh path with a size field that asks for fine
//! triangles only where the image has a slope or its edge ([`Grey::detail_distance`]), finer still
//! on a wall steeper than it is wide, and coarser ones farther from it; and as fine along the face's
//! border where the image raises the face right up to it (`border`). Each point inside the face then
//! moves along the face's normal there by the image's level under it; the face's border points
//! stay, so the face still meets its neighbours and the mesh stays closed. The face's sides are
//! then turned to run along the walls rather than across them (`align`), and the points its
//! shape does not need (on a level top, an even slope, along a straight wall) are taken out
//! (`thin`).
//! A relief that would fold into itself (taller than a concave face's curvature allows), or run
//! through another side of the body (sunk deeper than a plate is thick), is refused with the
//! height that fits.

mod align;
mod border;
mod grey;
mod map;
mod on_mesh;
mod picture;
mod thin;
mod tones;

pub use grey::{Grey, MAX_PIXELS, Smoothed, image_info};
pub use map::Mapping;
pub use tones::Tones;

use cad_values::Vec3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::body::Body;
use solidcraft_kernel::{FaceSurface, MESH_MIN_ANGLE, MeshSpec, ShapeLimit, face_surface, probe, watch};
use solidcraft_math::Vec3Geom;

use border::Border;
use map::FaceMap;
use picture::{Level, Picture};

/// The most triangles a relief may have unless the caller asks for another limit.
pub const DEFAULT_MAX_TRIANGLES: usize = 400_000;

/// The most times finer than the resolution a steep wall's triangles are.
const FINER: f64 = 2.0;

/// How many times more triangles than the result may have the relief may be raised with, before
/// the points its shape does not need are taken out (`thin`).
const BEFORE_THINNING: usize = 8;

/// The chord tolerance of the body's other faces, as a share of its size: a standard export's
/// (`MeshQuality::Standard` in the io crate).
const EXPORT_CHORD: f64 = 2e-4;

/// The finest chord tolerance the other faces take (mm), as an export's (`MIN_CHORD` there).
const MIN_CHORD: f64 = 1e-3;

/// How fast the asked triangle side grows with the distance from the image's slopes: half a
/// millimetre more side for each two millimetres farther.
const GRADE: f64 = 0.25;

/// Why a relief is not made.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ReliefError {
    /// The image cannot be read, or has no pixels or too many.
    #[error("the image: {0}")]
    Image(String),
    /// A number or a pick out of range.
    #[error("{0}")]
    Input(String),
    /// The kernel could not mesh or evaluate the body.
    #[error("the kernel: {0}")]
    Kernel(String),
    /// The relief would fold into itself on a concave face.
    #[error("the relief would fold into itself on this face: at most {max_height:.3} mm fits{}", with_base(*.base))]
    Folds {
        /// The tallest relief that does not fold (mm), with `base`.
        max_height: f64,
        /// The base offset lowered as much as the height (mm); 0 for a relief with none.
        base: f64,
    },
    /// The relief would pass through a part of the body the image does not move.
    #[error("the relief would run through another side of the body: at most about {max_height:.3} mm fits{}", with_base(*.base))]
    Crosses {
        /// About the tallest relief that does not (mm), with `base`.
        max_height: f64,
        /// The base offset lowered as much as the height (mm); 0 for a relief with none.
        base: f64,
    },
    /// The image asks for more triangles than the relief may be raised with.
    #[error("the resolution is too fine for an image this large: choose a coarser resolution or a narrower image")]
    TooFine,
    /// The mesh would have more triangles than allowed.
    #[error("the relief needs {count} triangles, more than the {cap} allowed: choose a coarser resolution or a narrower image")]
    TooManyTriangles { count: usize, cap: usize },
}

fn with_base(base: f64) -> String {
    if base == 0.0 { String::new() } else { format!(" with a base offset of {base:.3} mm") }
}

/// What to make.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Relief {
    /// The face, in the body's face order (not used on a mesh body).
    pub face: usize,
    /// Where the image's centre lies: a point on the face (taken onto it).
    pub anchor: Vec3,
    /// On a mesh body, the way the image faced when its centre was picked: where the body has
    /// changed since, the centre is found again along it. `None`: the point of the mesh nearest
    /// `anchor`. Not used on a solid, whose face says which it is.
    pub facing: Option<Vec3>,
    /// The image's width on the face (mm); its height follows the image's shape.
    pub width: f64,
    /// The image turned counter-clockwise seen from outside (radians). Unturned, an image on a
    /// flat face, or projected, reads upright seen from outside: on a top or bottom its width
    /// runs along world X, on a steeper face level and to the right. Wrapped round a curved face,
    /// its width runs along the face's first parameter (round a cylinder).
    pub angle: f64,
    /// How far white stands from black (mm).
    pub height: f64,
    /// How far the whole image is moved first, its dark parts as well (mm): out of the face, or into
    /// it when below 0, whichever way the image itself goes. Not for a tiled image, which covers
    /// the whole face.
    pub base: f64,
    /// How the image's greys are read.
    pub tones: Tones,
    /// Sunk into the face rather than raised from it.
    pub engrave: bool,
    /// Dark is high rather than light.
    pub invert: bool,
    /// How the image lies on the face.
    pub mapping: Mapping,
    /// The image repeated over the whole face, side by side from the one at the centre. On a
    /// face that closes round (a whole cylinder) with the image square to the turn, the tiles
    /// are scaled a little so a whole number of them goes round.
    pub tile: bool,
    /// The longest triangle side asked where the image has a slope (mm).
    pub resolution: f64,
    /// The most triangles the result may have; on a mesh body, besides as many as the body has.
    pub max_triangles: usize,
}

/// A relief made: the whole body as a closed mesh, its triangles counter-clockwise seen from
/// outside.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReliefMesh {
    pub positions: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    /// How many points moved off the face, those taken out after among them.
    pub moved: usize,
}

fn positive(x: f64) -> bool {
    x.is_finite() && x > 0.0
}

/// The relief `r` of `image` on `body`: laid ([`lay`]), then raised ([`raise`]).
///
/// # Errors
/// [`ReliefError`]: numbers out of range, a face or centre not on the body, a mesh
/// the kernel refuses, too many triangles, or a relief that folds.
pub fn relief(body: &Body, image: &Grey, r: &Relief) -> Result<ReliefMesh, ReliefError> {
    raise(&lay(body, image, r)?, r)
}

impl Relief {
    /// The relief whose [`Laid`] this one is raised from: the same for a relief sunk rather than
    /// raised, or a little taller or lower. One that stands at the image's edge whatever the
    /// image's level there (dark high, or the whole image moved) is laid as one with dark high,
    /// with fine triangles all along the edge. The height it is laid for (and the base offset) is
    /// the nearest of steps a factor √2 apart, so a wall's triangles are within a factor 2^¼
    /// (19 %) of the side its own height asks, and a relief never depends on the one made before
    /// it.
    pub fn laid_for(&self) -> Relief {
        let step = |v: f64| if positive(v) { ((v.log2() * 2.0).round() / 2.0).exp2() } else { v };
        Relief { height: step(self.height), base: step(self.base.abs()), engrave: false, invert: self.invert || self.base != 0.0, ..*self }
    }
}

/// The body meshed for an image laid on it, before it is raised: each point the image may move,
/// with the way it moves and what the image has there. [`raise`] makes a relief of it for every
/// [`Relief`] with the same [`Relief::laid_for`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Laid {
    positions: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    /// 0 for a triangle of the surface the image lies on, 1 for any other.
    part: Vec<u32>,
    /// For each point, where the image lies on it; `None` for a point that stays.
    under: Vec<Option<Under>>,
    /// How many of the first points are a mesh body's own (none of a solid's mesh).
    bodys_own: usize,
    /// How many triangles a mesh body has of its own, which do not count as the relief's (0 for a
    /// solid).
    bodys_triangles: usize,
    /// The one direction every point moves along, when the surface faces it all over.
    along: Option<Vec3>,
}

/// What lies at a point the image may move.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Under {
    /// The surface's outward unit normal, or the way a projected image is raised; at a tip, the
    /// way it moves for each millimetre its sides do ([`tip_way`]).
    way: Vec3,
    level: Level,
}

/// Lays `image` on `body` as `r` asks: what takes the most time of a relief, and is the same for
/// every relief with the same [`Relief::laid_for`].
///
/// Work watched by the kernel's watch ([`watch`]) stops soon after the watch asks it to.
///
/// # Errors
/// As [`relief`], but for a fold and the result's own triangle count.
pub fn lay(body: &Body, image: &Grey, r: &Relief) -> Result<Laid, ReliefError> {
    lay_with(body, image, r, FINER)
}

/// [`lay`], its steep walls' triangles at most `finer` times finer than the resolution (1: as
/// fine).
pub(crate) fn lay_with(body: &Body, image: &Grey, r: &Relief, finer: f64) -> Result<Laid, ReliefError> {
    check(r)?;
    let r = &r.laid_for();
    if body.is_mesh() { on_mesh::lay_on_mesh(body, image, r, finer) } else { lay_on_face(body, image, r, finer) }
}

fn check(r: &Relief) -> Result<(), ReliefError> {
    for (name, v) in [("width", r.width), ("height", r.height), ("resolution", r.resolution)] {
        if !positive(v) {
            return Err(ReliefError::Input(format!("the {name} must be a length above 0, not {v}")));
        }
    }
    if !(r.angle.is_finite() && r.anchor.x.is_finite() && r.anchor.y.is_finite() && r.anchor.z.is_finite()) {
        return Err(ReliefError::Input("the image's centre and angle must be numbers".into()));
    }
    if !r.base.is_finite() {
        return Err(ReliefError::Input("the base offset must be a length".into()));
    }
    if r.tile && r.base != 0.0 {
        return Err(ReliefError::Input("a tiled image covers the whole face: move the face itself instead of giving a base offset".into()));
    }
    if let Some(wrong) = r.tones.wrong() {
        return Err(ReliefError::Input(wrong));
    }
    Ok(())
}

/// An error once the watch over this thread's work asked it to stop.
pub(crate) fn go_on() -> Result<(), ReliefError> {
    if watch::cancelled() { Err(ReliefError::Kernel("the image relief was stopped".into())) } else { Ok(()) }
}

/// [`lay_with`] on a solid's face.
fn lay_on_face(body: &Body, image: &Grey, r: &Relief, finer: f64) -> Result<Laid, ReliefError> {
    let map = FaceMap::new(body, r.face, r.anchor, r.angle, r.mapping)?;
    let (w, h) = (image.width() as f64, image.height() as f64);
    let (mut iw, mut ih) = (r.width, r.width * h / w);
    if r.tile {
        let fit = fit_round(map.turn(), iw, ih);
        (iw, ih) = (iw * fit, ih * fit);
    }
    let picture = Picture::new(image, r, iw, ih, finer);
    // A twentieth of the resolution off the surface at most.
    let face_chord = (r.resolution * 0.05).max(body.size() * 1e-6);
    let lines = body.edge_polylines(face_chord).map_err(|e| ReliefError::Kernel(e.to_string()))?;
    let lines: Vec<[Vec3; 2]> = (body.record().edges.iter().zip(&lines))
        .filter(|(e, _)| {
            // An edge to another face: a seam of the face's own moves with it.
            let here = |f: u32| f as usize == r.face;
            e.uses.iter().any(|u| here(u.face)) && e.uses.iter().any(|u| !here(u.face))
        })
        .flat_map(|(_, points)| points.windows(2).filter_map(|w| Some([*w.first()?, *w.get(1)?])))
        .collect();
    let border = Border::new(&lines, r, finer, |p| map.image_xy_within(p, r.resolution).map(|xy| picture.level(xy)));
    // Once asked to stop, no point asks for finer triangles: the mesher then soon has no more to
    // split, on whichever thread it asks.
    let watched = watch::current();
    let size_at = |p: Vec3| -> f64 {
        if watched.as_ref().is_some_and(|w| w.cancelled()) {
            return f64::NAN;
        }
        map.image_xy_within(p, r.resolution).map_or(f64::NAN, |xy| picture.size(xy).min(border.size(p)))
    };
    // A flat face has no curve to follow, and its triangles are as fine as the size field asks: the
    // body's other faces are then meshed as a standard export meshes them (unless that is finer),
    // not to the relief's tolerance. A curved face takes the relief's tolerance everywhere, the
    // others with it.
    let flat = matches!(face_surface(body, r.face), Some(FaceSurface::Plane { .. }));
    let chord = if flat { face_chord.max(body.size() * EXPORT_CHORD).max(MIN_CHORD) } else { face_chord };
    let spec = MeshSpec { chord, size: None, min_angle: MESH_MIN_ANGLE };
    let field: Option<&(dyn Fn(Vec3) -> f64 + Sync)> = if picture.has_detail() || !border.is_level() { Some(&size_at) } else { None };
    let (mesh, stats) = body.welded_mesh(&spec, field).map_err(|e| ReliefError::Kernel(e.to_string()))?;
    go_on()?;
    // The mesher stopped at the most points it gives a face, with triangles longer than asked left:
    // the image would come out coarse there, and nothing would say so.
    if stats.unshaped.iter().any(|u| u.face == r.face && u.limits.contains(&ShapeLimit::Points)) {
        return Err(ReliefError::TooFine);
    }
    within(mesh.triangles.len(), 0, r, true)?;
    // The points inside the face: on its triangles and on no other face's.
    let n = mesh.positions.len();
    let (mut on_face, mut elsewhere) = (vec![false; n], vec![false; n]);
    for (t, &f) in mesh.triangles.iter().zip(&mesh.tri_face) {
        let marks = if f as usize == r.face { &mut on_face } else { &mut elsewhere };
        for &i in t {
            if let Some(m) = marks.get_mut(i as usize) {
                *m = true;
            }
        }
    }
    let face = map.face();
    let normals = probe::probe(map.body(), "image relief: normals", |pr| {
        (0..n)
            .map(|i| {
                let inside = on_face.get(i).copied().unwrap_or(false) && !elsewhere.get(i).copied().unwrap_or(true);
                if !inside {
                    return Ok(None);
                }
                let p = mesh.positions.get(i).copied().unwrap_or(Vec3::new(0.0, 0.0, 0.0));
                pr.outward_normal(face, [p.x, p.y, p.z]).map(|n| Some(Vec3::new(n[0], n[1], n[2]))).ok_or(i)
            })
            .collect::<Vec<Result<Option<Vec3>, usize>>>()
    })
    .map_err(|e| ReliefError::Kernel(e.to_string()))?;
    let mut under = vec![None; n];
    for (i, normal) in normals.into_iter().enumerate() {
        let normal = match normal {
            Ok(Some(v)) => v.normalized(),
            Ok(None) => continue,
            Err(_) => None,
        };
        // A point the image does not reach (off the flat, or facing away from a projection)
        // stays.
        let Some(level) = mesh.positions.get(i).and_then(|p| map.image_xy(*p)).map(|xy| picture.level(xy)) else { continue };
        let way = match normal {
            Some(way) => way,
            // A tip (a cone's) has no normal of its own: it stays too where the image has nothing.
            None if level.nothing() => continue,
            None => tip_way(&mesh.positions, &mesh.triangles, &mesh.tri_face, r.face, i)
                .ok_or_else(|| ReliefError::Kernel(format!("no normal at point {i} of the face")))?,
        };
        if let Some(u) = under.get_mut(i) {
            *u = Some(Under { way, level });
        }
    }
    let part = mesh.tri_face.iter().map(|&f| u32::from(f as usize != r.face)).collect();
    Ok(Laid { positions: mesh.positions, triangles: mesh.triangles, part, under, bodys_own: 0, bodys_triangles: 0, along: None })
}

/// How far a tip moves at most, in heights of the relief ([`tip_way`]): a needle's would shoot off.
const TIP_MOST: f64 = 4.0;

/// The way the point `tip` of the face moves where the face has no normal (a cone's tip): along
/// the middle of its triangles' normals, so much farther than the relief's height that the tip
/// stays a tip of the raised sides round it (each moved by the height along its own normal).
/// `None` where those normals have no middle.
fn tip_way(positions: &[Vec3], triangles: &[[u32; 3]], tri_face: &[u32], face: usize, tip: usize) -> Option<Vec3> {
    let round: Vec<(Vec3, f64)> = triangles
        .iter()
        .zip(tri_face)
        .filter(|(_, f)| **f as usize == face)
        .filter_map(|(t, _)| {
            let k = t.iter().position(|&i| i as usize == tip)?;
            let at = |j: usize| positions.get(t[(k + j) % 3] as usize).copied();
            let (p, a, b) = (at(0)?, at(1)?, at(2)?);
            let normal = (a - p).cross(b - p);
            let angle = normal.len().atan2((a - p).dot(b - p));
            Some((normal.normalized()?, angle))
        })
        .collect();
    let middle = (round.iter().fold(Vec3::new(0.0, 0.0, 0.0), |s, (n, w)| s + *n * *w)).normalized()?;
    let (lean, all) = round.iter().fold((0.0, 0.0), |(s, all), (n, w)| (s + (*n).dot(middle) * w, all + w));
    let lean = lean / all;
    (lean > 0.0).then(|| middle * (1.0 / lean).min(TIP_MOST))
}

/// The relief `r` raised from `laid`, which must be [`lay`]'s for the same [`Relief::laid_for`].
///
/// # Errors
/// [`ReliefError`]: numbers out of range, a relief that folds, or too many triangles.
pub fn raise(laid: &Laid, r: &Relief) -> Result<ReliefMesh, ReliefError> {
    raise_with(laid, r, true, true)
}

/// [`raise`], the surface's sides turned to follow the image ([`align::align_edges`]) or not, and
/// the points its shape does not need taken out ([`thin::thin`]) or not.
pub(crate) fn raise_with(laid: &Laid, r: &Relief, align: bool, thin: bool) -> Result<ReliefMesh, ReliefError> {
    check(r)?;
    let from = &laid.positions;
    let sign = if r.engrave { -1.0 } else { 1.0 };
    let mut positions = from.clone();
    let mut moved = 0usize;
    for (p, under) in positions.iter_mut().zip(&laid.under) {
        let Some(u) = under else { continue };
        let by = sign * r.height * u.level.raised(r.invert) + r.base * u.level.covered();
        if by != 0.0 {
            *p += u.way * by;
            moved += 1;
        }
    }
    // Projected on a mesh body, every point moves along the one direction by the image's level at
    // its own place in the image: each triangle keeps its shadow on the image's plane, so the
    // patch (which faces that way all over) still does, and cannot fold, however steeply an
    // earlier relief's walls under it are lifted into new ones. Otherwise a point moves along its
    // own normal, and a triangle that turns over on the way is a fold.
    let faces = |[a, b, c]: [Vec3; 3], n: Vec3| (b - a).cross(c - a).dot(n) > 0.0;
    let corners = |t: &[u32; 3]| Some([*positions.get(t[0] as usize)?, *positions.get(t[1] as usize)?, *positions.get(t[2] as usize)?]);
    let unfolded = |tris: &[[u32; 3]]| -> f64 {
        match laid.along {
            Some(n) => {
                let facing = tris.iter().zip(&laid.part).filter(|(_, f)| **f == 0).all(|(t, _)| corners(t).is_some_and(|t| faces(t, n)));
                if facing { 1.0 } else { 0.0 }
            }
            None => fold_limit(from, &positions, tris, &laid.part, 0),
        }
    };
    let fits = unfolded(&laid.triangles);
    if fits < 1.0 {
        return Err(ReliefError::Folds { max_height: r.height * fits * 0.99, base: r.base * fits * 0.99 });
    }
    go_on()?;
    // Sides turned along the walls; kept only if no triangle turns over on the way up.
    let mut triangles = laid.triangles.clone();
    if align {
        let mut turned = triangles.clone();
        if align::align_edges(from, &positions, &mut turned, &laid.part, 0) > 0 && unfolded(&turned) >= 1.0 {
            triangles = turned;
        }
        go_on()?;
    }
    if thin {
        let on: Vec<bool> = laid.part.iter().map(|&f| f == 0).collect();
        // A mesh body's own points stay where the image does not raise them: it is not the
        // relief's to change there.
        let may_go = |i: usize| i >= laid.bodys_own || positions.get(i) != from.get(i);
        let unfolded = |flat: [Vec3; 3], up: [Vec3; 3]| match laid.along {
            Some(n) => faces(flat, n) && faces(up, n),
            None => folds_at(flat, up) > 1.0,
        };
        triangles = thin::thin(from, &positions, &triangles, &on, r.resolution, may_go, unfolded);
        go_on()?;
    }
    within(triangles.len(), laid.bodys_triangles, r, false)?;
    let fits = passes(from, &positions, &triangles, r.resolution);
    if fits < 1.0 {
        return Err(ReliefError::Crosses { max_height: r.height * fits, base: r.base * fits });
    }
    if thin {
        (positions, triangles) = thin::used(&positions, &triangles);
    }
    Ok(ReliefMesh { positions, triangles, moved })
}

/// Refuses `count` triangles when the result `r` asks may not have as many besides `own`, the mesh
/// body's before the relief; `raw`: they are still to be thinned, and may be [`BEFORE_THINNING`]
/// times more.
pub(crate) fn within(count: usize, own: usize, r: &Relief, raw: bool) -> Result<(), ReliefError> {
    let count = count.saturating_sub(own);
    if raw {
        return if count > r.max_triangles.saturating_mul(BEFORE_THINNING) { Err(ReliefError::TooFine) } else { Ok(()) };
    }
    if count > r.max_triangles { Err(ReliefError::TooManyTriangles { count, cap: r.max_triangles }) } else { Ok(()) }
}

/// How many times the share of a relief that fits is halved in on ([`passes`]): to a thousandth.
const HALVINGS: usize = 10;

/// The share in [0, 1] of the move from `from` to `to` at which the triangles with a point that
/// moves do not pass through those with none: 1 when the whole move does not. Nothing is refused
/// for a body whose triangles there pass through each other before the move (a poor scan).
fn passes(from: &[Vec3], to: &[Vec3], triangles: &[[u32; 3]], resolution: f64) -> f64 {
    let moves = |t: &[u32; 3]| t.iter().any(|&i| from.get(i as usize) != to.get(i as usize));
    let (moved, still): (Vec<[u32; 3]>, Vec<[u32; 3]>) = triangles.iter().partition(|t| moves(t));
    if moved.is_empty() || still.is_empty() {
        return 1.0;
    }
    let still = solidcraft_geom::Mesh { positions: from.to_vec(), triangles: still, ..Default::default() };
    let mut at = solidcraft_geom::Mesh { positions: to.to_vec(), triangles: moved, ..Default::default() };
    let tol = resolution * 1e-3;
    if !at.crosses(&still, tol) {
        return 1.0;
    }
    let mut crosses = |share: f64| {
        at.positions = from.iter().zip(to).map(|(a, b)| *a + (*b - *a) * share).collect();
        at.crosses(&still, tol)
    };
    if crosses(0.0) {
        return 1.0;
    }
    let (mut fits, mut not) = (0.0, 1.0);
    for _ in 0..HALVINGS {
        let middle = (fits + not) / 2.0;
        if crosses(middle) { not = middle } else { fits = middle }
    }
    fits
}

/// Where an image relief's image lies at its centre, for handles that move and turn it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageFrame {
    /// The image's centre, on the face.
    pub centre: Vec3,
    /// The face's outward normal there.
    pub normal: Vec3,
    /// The way the image's x (its width, left to right) runs on the face there: a unit
    /// direction square to the normal.
    pub x: Vec3,
}

/// The [`ImageFrame`] of the image `width` wide laid on `face` of `body` with its centre at
/// `anchor`, turned by `angle` (radians) and laid on by `mapping`, as [`relief`] lays it. On a
/// mesh body `face` is not used; `facing` is [`Relief::facing`], used on a mesh body only.
///
/// # Errors
/// [`ReliefError::Input`] for a face or centre not on the body, or a centre where the image has no
/// direction (a pole); [`ReliefError::Kernel`] for a face that does not evaluate.
pub fn image_frame(
    body: &Body,
    face: usize,
    anchor: Vec3,
    angle: f64,
    mapping: Mapping,
    width: f64,
    facing: Option<Vec3>,
) -> Result<ImageFrame, ReliefError> {
    if let Some((positions, triangles)) = body.triangle_mesh() {
        let f = on_mesh::mesh_frame(positions, triangles, anchor, angle, width, facing)?;
        return Ok(ImageFrame { centre: f.centre, normal: f.normal, x: f.x });
    }
    let map = FaceMap::new(body, face, anchor, angle, mapping)?;
    let (centre, normal, x) = map.frame().ok_or_else(|| ReliefError::Input("the image has no direction at its centre; move it".into()))?;
    Ok(ImageFrame { centre, normal, x })
}

/// The scale that makes a whole number of `iw` × `ih` tiles go once round a face, given the
/// image step of one turn round it (`turn`, from [`FaceMap::turn`]): 1 when the face does not
/// close round, or the turn runs aslant the image (no whole number of tiles meets itself there).
fn fit_round(turn: Option<[f64; 2]>, iw: f64, ih: f64) -> f64 {
    let Some([tx, ty]) = turn else { return 1.0 };
    let len = tx.hypot(ty);
    // Square to the image within a millionth of a radian.
    let tile = if ty.abs() <= 1e-6 * len {
        iw
    } else if tx.abs() <= 1e-6 * len {
        ih
    } else {
        return 1.0;
    };
    if !(positive(len) && positive(tile)) {
        return 1.0;
    }
    len / ((len / tile).round().max(1.0) * tile)
}

/// A relief as a mesh body (coincident points merged, a closed mesh wound outward).
///
/// # Errors
/// [`ReliefError::Kernel`] for a mesh the kernel refuses as a body.
pub fn as_body(made: &ReliefMesh) -> Result<Body, ReliefError> {
    solidcraft_kernel::mesh_body(&made.positions, &made.triangles).map_err(|e| ReliefError::Kernel(e.to_string()))
}

/// The largest share `t` in [0, 1] of the move from `from` to `to` for which no triangle of
/// `face` turns over (its normal stays on the side of its normal before the move).
fn fold_limit(from: &[Vec3], to: &[Vec3], triangles: &[[u32; 3]], tri_face: &[u32], face: usize) -> f64 {
    let mut limit = 1.0f64;
    let get = |ps: &[Vec3], i: u32| ps.get(i as usize).copied();
    for (t, &f) in triangles.iter().zip(tri_face) {
        if f as usize != face {
            continue;
        }
        let (Some(a), Some(b), Some(c), Some(a1), Some(b1), Some(c1)) =
            (get(from, t[0]), get(from, t[1]), get(from, t[2]), get(to, t[0]), get(to, t[1]), get(to, t[2]))
        else {
            continue;
        };
        let s = folds_at([a, b, c], [a1, b1, c1]);
        if s <= 1.0 {
            limit = limit.min(s.max(0.0));
        }
    }
    limit
}

/// The share of the move from `from` to `to` at which a triangle turns over; infinite when it does
/// not (or has no area to turn).
fn folds_at([a, b, c]: [Vec3; 3], [a1, b1, c1]: [Vec3; 3]) -> f64 {
    // Sides at share s: e(s) = e0 + s de; the normal (e1 × e2)(s) is quadratic in s, and so is
    // its dot with the normal before the move: q(s) = k0 + k1 s + k2 s².
    let (e1, e2) = (b - a, c - a);
    let (d1, d2) = ((b1 - a1) - e1, (c1 - a1) - e2);
    let n0 = e1.cross(e2);
    let k0 = n0.dot(n0);
    if !(k0 > 0.0) {
        return f64::INFINITY;
    }
    let k1 = (e1.cross(d2) + d1.cross(e2)).dot(n0);
    let k2 = d1.cross(d2).dot(n0);
    first_root(k0, k1, k2)
}

/// The smallest root above 0 of k0 + k1 s + k2 s² (k0 > 0); infinite when there is none.
fn first_root(k0: f64, k1: f64, k2: f64) -> f64 {
    if k2.abs() <= 1e-12 * (k0.abs() + k1.abs()) {
        return if k1 < 0.0 { -k0 / k1 } else { f64::INFINITY };
    }
    let disc = k1 * k1 - 4.0 * k2 * k0;
    if disc < 0.0 {
        return f64::INFINITY;
    }
    let r = disc.sqrt();
    [(-k1 - r) / (2.0 * k2), (-k1 + r) / (2.0 * k2)].into_iter().filter(|s| *s > 0.0).fold(f64::INFINITY, f64::min)
}

#[cfg(test)]
mod tests;
