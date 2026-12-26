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
//! That is Mesh mode. In Spline mode (`spline`) the face is raised as one smooth spline face and the
//! body stays an exact solid.
//! A relief that would fold into itself (taller than a concave face's curvature allows), or run
//! through another side of the body (sunk deeper than a plate is thick), is refused with the
//! height that fits.

mod border;
mod grey;
mod map;
mod on_mesh;
mod picture;
mod spline;
mod tones;

pub use grey::{Grey, MAX_PIXELS, Smoothed, image_info};
pub use map::Mapping;
pub use spline::spline_relief;
pub use tones::Tones;

use std::cell::RefCell;
use std::collections::HashSet;

use cad_geom::UnitVec3;
use cad_geom::det::DetMath;
use cad_geom::relief::fold::{self, Way};
use cad_geom::relief::image_map::DrawnLine;
use cad_geom::relief::shading::{self, Shaded};
use cad_geom::relief::{align, image_map, patch, thin};
use cad_geom::vec_geom::line_point_distance;
use cad_values::Vec3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::{Body, FaceSurface, MESH_MIN_ANGLE, MeshSpec, ShapeLimit, WeldedMesh, face_surface, probe, watch};

use border::Border;
use map::FaceMap;
use picture::{Level, Picture};

/// The most triangles a relief may have unless the caller asks for another limit: about as many
/// as are left, thinned, of the most the kernel's mesher gives one face. A depth map that slopes
/// nearly everywhere, 95 mm wide, has 590,000 at a resolution of 0.1 mm.
pub const DEFAULT_MAX_TRIANGLES: usize = 1_000_000;

/// The most times finer than the resolution a steep wall's triangles are.
const FINER: f64 = 2.0;

/// How many times more triangles than the result may have the relief may be raised with, before
/// the points its shape does not need are taken out (`thin`).
const BEFORE_THINNING: usize = 4;

/// The chord tolerance of the body's other faces, as a share of its size: a standard export's
/// (`MeshQuality::Standard` in the io crate).
const EXPORT_CHORD: f64 = 2e-4;

/// The finest chord tolerance the other faces take (mm), as an export's (`MIN_CHORD` there).
const MIN_CHORD: f64 = 1e-3;

/// How fast the asked triangle side grows with the distance from the image's slopes: half a
/// millimetre more side for each two millimetres farther.
const GRADE: f64 = 0.25;

/// What a refusal of Spline mode ends with, by which the dialog knows to offer Mesh mode.
pub const OR_MESH: &str = "(or choose Mesh mode)";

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
    /// The work stopped before it was done (cancelled, or out of fuel): no answer about the relief.
    #[error("the kernel: {0}")]
    Stopped(String),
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
    /// Spline mode does not make this relief: why.
    #[error("{0} {OR_MESH}")]
    NotSpline(String),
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
    /// The longest triangle side asked where the image has a slope (mm). One finer than the image's
    /// pixels that would take too many triangles is taken as the pixels' size.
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
    /// The shading normals at each triangle's corners, where the mesh body had its own; empty
    /// otherwise, as on a solid.
    pub normals: Vec<[Vec3; 3]>,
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
        let step = |v: f64| if positive(v) { ((v.det_log2() * 2.0).round() / 2.0).det_exp2() } else { v };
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
    /// The resolution it was meshed at (mm).
    resolution: f64,
    /// How many of the first points are a mesh body's own (none of a solid's mesh).
    bodys_own: usize,
    /// How many triangles a mesh body has of its own, which do not count as the relief's (0 for a
    /// solid).
    bodys_triangles: usize,
    /// The one direction every point moves along, when the surface faces it all over.
    along: Option<Vec3>,
    /// A mesh body's own triangles and their corners' shading normals, when it has any.
    shaded: Option<(Vec<[u32; 3]>, Vec<[Vec3; 3]>)>,
}

/// What lies at a point the image may move.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Under {
    /// The surface's outward unit normal, or the way a projected image is raised; at a tip, the
    /// way it moves for each millimetre its sides do ([`fold::tip_direction`]).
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
    let lay_at = |r: &Relief| if body.is_mesh() { on_mesh::lay_on_mesh(body, image, r, finer) } else { lay_on_face(body, image, r, finer) };
    // Finer than the image's pixels there is nothing more in the image to show: where that would
    // take too many triangles, the pixels' own size gives all it has.
    let pixel = r.width / image.width() as f64;
    match lay_at(r) {
        Err(ReliefError::TooFine) if pixel > r.resolution => lay_at(&Relief { resolution: pixel, ..*r }),
        laid => laid,
    }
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
    if watch::cancelled() { Err(ReliefError::Stopped("the image relief was stopped".into())) } else { Ok(()) }
}

/// The kernel's error in the middle of a relief: stopped work once the watch asked it to stop.
pub(crate) fn kernel_error(e: impl std::fmt::Display) -> ReliefError {
    if watch::cancelled() { ReliefError::Stopped(e.to_string()) } else { ReliefError::Kernel(e.to_string()) }
}

/// [`lay_with`] on a solid's face.
fn lay_on_face(body: &Body, image: &Grey, r: &Relief, finer: f64) -> Result<Laid, ReliefError> {
    let map = FaceMap::new(body, r.face, r.anchor, r.angle, r.mapping)?;
    let (w, h) = (image.width() as f64, image.height() as f64);
    let (mut iw, mut ih) = (r.width, r.width * h / w);
    if r.tile {
        let fit = image_map::tiles_round(map.turn(), iw, ih);
        (iw, ih) = (iw * fit, ih * fit);
    }
    let picture = Picture::new(image, r, iw, ih, finer);
    // A twentieth of the resolution off the surface at most.
    let face_chord = (r.resolution * 0.05).max(body.size() * 1e-6);
    let lines = body.edge_polylines(face_chord).map_err(kernel_error)?;
    let record = body.try_record().map_err(kernel_error)?;
    let lines: Vec<[Vec3; 2]> = (record.edges.iter().zip(&lines))
        .filter(|(e, _)| {
            // An edge to another face: a seam of the face's own moves with it.
            let here = |f: u32| f as usize == r.face;
            e.uses.iter().any(|u| here(u.face)) && e.uses.iter().any(|u| !here(u.face))
        })
        .flat_map(|(_, points)| points.windows(2).filter_map(|w| Some([*w.first()?, *w.get(1)?])))
        .collect();
    let border = Border::new(&lines, r, finer, picture.has_detail(), |p| map.image_xy_within(p, r.resolution).map(|xy| picture.level(xy)));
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
    let (WeldedMesh { positions, triangles, tri_face, .. }, stats) = body.welded_mesh(&spec, field).map_err(kernel_error)?;
    go_on()?;
    // The mesher stopped at the most points it gives a face, with triangles longer than asked left:
    // the image would come out coarse there, and nothing would say so.
    if stats.unshaped.iter().any(|u| u.face == r.face && u.limits.contains(&ShapeLimit::Points)) {
        return Err(ReliefError::TooFine);
    }
    within(triangles.len(), 0, r, true)?;
    // The points inside the face: on its triangles and on no other face's.
    let n = positions.len();
    let on_face = |t: usize| tri_face.get(t).is_some_and(|&f| f as usize == r.face);
    let inside = fold::inner_points(n, &triangles, on_face);
    let face = map.face();
    let normals = probe::probe(map.body(), "image relief: normals", |pr| {
        (0..n)
            .map(|i| {
                if !inside.get(i).copied().unwrap_or(false) {
                    return Ok(None);
                }
                let p = positions.get(i).copied().unwrap_or(Vec3::new(0.0, 0.0, 0.0));
                pr.outward_normal(face, [p.x, p.y, p.z]).map(|n| Some(Vec3::new(n[0], n[1], n[2]))).ok_or(i)
            })
            .collect::<Vec<Result<Option<Vec3>, usize>>>()
    })
    .map_err(kernel_error)?;
    let mut under = vec![None; n];
    for (i, normal) in normals.into_iter().enumerate() {
        let normal = match normal {
            Ok(Some(v)) => v,
            Ok(None) => continue,
            // No normal from the kernel: as a tip.
            Err(_) => Vec3::new(0.0, 0.0, 0.0),
        };
        // A point the image does not reach (off the flat, or facing away from a projection)
        // stays.
        let Some(level) = positions.get(i).and_then(|p| map.image_xy(*p)).map(|xy| picture.level(xy)) else { continue };
        let way = match fold::point_way(normal, || fold::tip_direction(&positions, &triangles, on_face, i, TIP_MOST)) {
            Way::Normal(way) => way,
            // A tip (a cone's) has no normal of its own: it stays too where the image has nothing.
            Way::Tip(_) if level.nothing() => continue,
            Way::Tip(way) => way.ok_or_else(|| ReliefError::Kernel(format!("no normal at point {i} of the face")))?,
        };
        if let Some(u) = under.get_mut(i) {
            *u = Some(Under { way, level });
        }
    }
    let part = tri_face.iter().map(|&f| u32::from(f as usize != r.face)).collect();
    Ok(Laid { positions, triangles, part, under, resolution: r.resolution, bodys_own: 0, bodys_triangles: 0, along: None, shaded: None })
}

/// How far a tip moves at most, in heights of the relief ([`fold::tip_direction`]): a needle's would
/// shoot off.
const TIP_MOST: f64 = 4.0;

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
    let Laid { positions: from, triangles: laid_triangles, part, under, resolution, bodys_own, bodys_triangles, along, shaded } = laid;
    let sign = if r.engrave { -1.0 } else { 1.0 };
    let mut positions = from.clone();
    let mut moved = 0usize;
    for (p, under) in positions.iter_mut().zip(under) {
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
    let on = |t: usize| part.get(t).is_some_and(|&f| f == 0);
    let folds_at = |tris: &[[u32; 3]]| -> Option<f64> {
        match along {
            Some(n) => (!fold::all_face_along(&positions, tris, on, *n)).then_some(0.0),
            None => fold::fold_limit(from, &positions, tris, on),
        }
    };
    if let Some(fits) = folds_at(laid_triangles) {
        return Err(ReliefError::Folds { max_height: r.height * fits * 0.99, base: r.base * fits * 0.99 });
    }
    go_on()?;
    // Sides turned along the walls; kept only if no triangle turns over on the way up.
    let mut triangles = laid_triangles.clone();
    if align {
        let mut turned = triangles.clone();
        if align::align_edges(from, &positions, &mut turned, on, watch::cancelled) > 0 && folds_at(&turned).is_none() {
            triangles = turned;
        }
        go_on()?;
    }
    if thin {
        let flags: Vec<bool> = part.iter().map(|&f| f == 0).collect();
        // A mesh body's own points stay where the image does not raise them: it is not the
        // relief's to change there. Nor do the points its cuts left past the image's edge (each
        // cut halves the neighbour's side too, so they run on far over the body's triangles):
        // taken out again, they would join the body's points into triangles it never had.
        let may_go = |i: usize| {
            let raised = positions.get(i) != from.get(i);
            let covered = || under.get(i).copied().flatten().is_some_and(|u| u.level.covered() > 0.0);
            raised || (i >= *bodys_own && (*bodys_own == 0 || covered()))
        };
        let unfolded = |flat: [Vec3; 3], up: [Vec3; 3]| match along {
            Some(n) => fold::faces_along(flat, *n) && fold::faces_along(up, *n),
            None => fold::folds_at(flat, up) > 1.0,
        };
        triangles = thin::thin(from, &positions, &triangles, &flags, *resolution, may_go, unfolded, watch::cancelled);
        go_on()?;
    }
    within(triangles.len(), *bodys_triangles, r, false)?;
    let fits = passes(from, &positions, &triangles, *resolution)?;
    go_on()?;
    if fits < 1.0 {
        return Err(ReliefError::Crosses { max_height: r.height * fits, base: r.base * fits });
    }
    let normals = match shaded {
        Some((triangles_own, normals)) => shading::carried(Shaded { triangles: triangles_own, normals }, from, &positions, &triangles),
        None => Vec::new(),
    };
    if thin {
        (positions, triangles) = thin::used(&positions, &triangles);
    }
    Ok(ReliefMesh { positions, triangles, normals, moved })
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

/// How far short of another side of the body a relief stops, as a share of the resolution.
const CLEARANCE: f64 = 1e-3;

/// The share in [0, 1] of the move from `from` to `to` at which the triangles with a point that
/// moves stay clear of those with none: 1 when they do over the whole move. Each point is tried a
/// little farther ([`CLEARANCE`]) than it goes, so the two neither pass nor touch. Two triangles
/// that pass through each other before the move (a poor scan, or a body of shells pushed into each
/// other) are not the relief's doing: a crossing between the same two triangles counts for nothing,
/// nor does any between the same two shells, which are in each other wherever the relief puts them.
/// Every other one counts, also where both triangles crossed some other one before. A shell with no
/// point that moves, which the move goes all the way over, counts as crossed from there on: clear at
/// the end, it would be left inside the relief (or a hollow of the body outside it).
///
/// # Errors
/// When the watch over this thread's work asks it to stop.
fn passes(from: &[Vec3], to: &[Vec3], triangles: &[[u32; 3]], resolution: f64) -> Result<f64, ReliefError> {
    let moves = |t: &[u32; 3]| t.iter().any(|&i| from.get(i as usize) != to.get(i as usize));
    let (moved, still): (Vec<[u32; 3]>, Vec<[u32; 3]>) = triangles.iter().partition(|t| moves(t));
    if moved.is_empty() || still.is_empty() {
        return Ok(1.0);
    }
    // Each triangle is a face of its own, so a crossing says which two it is between.
    let mesh = |positions: &[Vec3], triangles: &[[u32; 3]]| solidcraft_geom::Mesh {
        positions: positions.to_vec(),
        triangles: triangles.to_vec(),
        tri_face: (0..triangles.len()).map(|i| u32::try_from(i).unwrap_or(u32::MAX)).collect(),
        ..Default::default()
    };
    let (rest, mut at) = (mesh(from, &still), mesh(from, &moved));
    let clearance = resolution * CLEARANCE;
    let tol = clearance * 0.1;
    let moved_by = |share: f64| -> Vec<Vec3> {
        let farther = |a: Vec3, b: Vec3| UnitVec3::new(b - a).map_or(Vec3::ZERO, |way| Vec3::from(way) * clearance);
        from.iter().zip(to).map(|(a, b)| *a + (*b - *a) * share + farther(*a, *b)).collect()
    };
    let shells = fold::shells(from.len(), triangles);
    let apart = fold::shells_apart(from, &shells, &moved, &still);
    at.positions = moved_by(1.0);
    if !at.crosses(&rest, tol) && !fold::goes_over(from, &at.positions, &moved, apart.iter().map(|(_, p)| *p)) {
        return Ok(1.0);
    }
    go_on()?;
    // What crosses before the move: pairs of triangles, and pairs of shells.
    let shell = |of: &[[u32; 3]], i: u32| of.get(i as usize).and_then(|t| shells.get(t[0] as usize)).copied();
    let before = RefCell::new((HashSet::new(), HashSet::new()));
    at.positions = from.to_vec();
    at.crosses_except(&rest, tol, |_, i, j| {
        let (pairs, between) = &mut *before.borrow_mut();
        pairs.insert((i, j));
        let (a, b) = (shell(&moved, i), shell(&still, j));
        if a != b {
            between.insert((a, b));
        }
        true
    });
    let (pairs, between) = before.into_inner();
    let within_before = |s: usize| between.iter().any(|(_, b)| *b == Some(s));
    let apart: Vec<Vec3> = apart.into_iter().filter(|(s, _)| !within_before(*s)).map(|(_, p)| p).collect();
    let mut crosses = |share: f64| -> Result<bool, ReliefError> {
        go_on()?;
        at.positions = moved_by(share);
        let known = |_: Vec3, i: u32, j: u32| pairs.contains(&(i, j)) || between.contains(&(shell(&moved, i), shell(&still, j)));
        Ok(at.crosses_except(&rest, tol, known) || fold::goes_over(from, &at.positions, &moved, apart.iter().copied()))
    };
    if !crosses(1.0)? {
        return Ok(1.0);
    }
    let (mut fits, mut not) = (0.0, 1.0);
    for _ in 0..HALVINGS {
        let middle = (fits + not) / 2.0;
        if crosses(middle)? { not = middle } else { fits = middle }
    }
    Ok(fits)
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

/// A sketch line an image is placed by ([`place_on_line`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaceLine {
    /// Where the line starts: the image's left.
    pub from: Vec3,
    /// Where it ends: the image's right.
    pub to: Vec3,
    /// The normal of the line's sketch: the line's middle is taken along it onto the face.
    pub normal: Vec3,
    /// A point picked on the face: where the middle meets the face more than once (the two sides
    /// of a cylinder), the place nearest this one is taken.
    pub near: Vec3,
}

/// Where `line` puts an image on `face` of `body`, as [`Relief`] takes it: the centre, the width
/// and the angle. The centre is the line's middle taken along its sketch's normal onto the face (on
/// a mesh body, onto the side of it that faces as `facing` does), the width is the line's length,
/// and the image's width runs the line's way, from its start to its end, as seen square to the face.
///
/// # Errors
/// [`ReliefError::Input`] for a line of no length, one that points straight at the face, or one
/// whose middle is not over it; [`ReliefError::Kernel`] for a face that does not evaluate.
pub fn place_on_line(body: &Body, face: usize, line: &PlaceLine, mapping: Mapping, facing: Option<Vec3>) -> Result<(Vec3, f64, f64), ReliefError> {
    let drawn = DrawnLine::new(line.from, line.to).ok_or_else(|| ReliefError::Input("the sketch line has no length".into()))?;
    let unturned = if body.is_mesh() {
        over_mesh(body, &drawn, line, mapping, facing)?
    } else {
        let middle = over_face(body, face, drawn.middle, line)?;
        image_frame(body, face, middle, 0.0, mapping, drawn.length, None).map_err(not_over)?
    };
    let angle = drawn
        .angle_from(unturned.normal, unturned.x)
        .ok_or_else(|| ReliefError::Input("the sketch line points straight at the face; draw it along the face".into()))?;
    Ok((unturned.centre, drawn.length, angle))
}

/// What a centre that is nowhere on the face means for a line's middle.
fn not_over(e: ReliefError) -> ReliefError {
    if matches!(e, ReliefError::Input(_)) { ReliefError::Input(NOT_OVER.into()) } else { e }
}

/// The unturned image's frame on the mesh body `body` where the middle of `drawn` meets it: along
/// the normal of the line's sketch, on the side facing as `facing` does, or straight along `facing`
/// where that way misses the side (a sketch standing on it, or one leaning past its edge).
fn over_mesh(body: &Body, drawn: &DrawnLine, line: &PlaceLine, mapping: Mapping, facing: Option<Vec3>) -> Result<ImageFrame, ReliefError> {
    let frame = |middle: Vec3| image_frame(body, 0, middle, 0.0, mapping, drawn.length, facing).map_err(not_over);
    let sketch = facing.zip(body.triangle_mesh());
    let met = sketch.and_then(|(f, (positions, triangles))| patch::side_along(positions, triangles, drawn.middle, line.normal, f));
    if let Some(middle) = met {
        return frame(middle);
    }
    let frame = frame(drawn.middle)?;
    // The nearest point is given where the line along `facing` misses the mesh: that is not over it.
    let along = facing.and_then(UnitVec3::new).map_or(frame.normal, Vec3::from);
    let reach = (body.size() * 1e-2).max(1e-3);
    if line_point_distance(drawn.middle, along, frame.centre) <= reach { Ok(frame) } else { Err(ReliefError::Input(NOT_OVER.into())) }
}

/// Why a line's middle has no place on the face.
const NOT_OVER: &str = "the middle of the sketch line is not over the face";

/// `middle` taken along the normal of `line`'s sketch onto `face`, the place nearest the picked
/// point; `middle` itself where the face is not met, for the face's own rule of what is near it.
fn over_face(body: &Body, face: usize, middle: Vec3, line: &PlaceLine) -> Result<Vec3, ReliefError> {
    let Some(n) = UnitVec3::new(line.normal).map(Vec3::from) else { return Ok(middle) };
    // From outside the body, which lies within its size of the picked point.
    let start = middle - n * (body.size() + middle.dist(line.near));
    let hits = body.face_hits_by_ray([start.x, start.y, start.z], [n.x, n.y, n.z]).map_err(kernel_error)?;
    let places = hits.iter().filter(|h| h.face == face).map(|h| Vec3::new(h.point[0], h.point[1], h.point[2]));
    Ok(places.min_by(|a, b| a.dist(line.near).total_cmp(&b.dist(line.near))).unwrap_or(middle))
}

/// A relief as a mesh body (coincident points merged, a closed mesh wound outward), with the shading
/// it has.
///
/// # Errors
/// [`ReliefError::Kernel`] for a mesh the kernel refuses as a body.
pub fn as_body(made: &ReliefMesh) -> Result<Body, ReliefError> {
    let ReliefMesh { positions, triangles, normals, .. } = made;
    solidcraft_kernel::mesh_body_with_normals(positions, triangles, normals).map_err(kernel_error)
}

#[cfg(test)]
mod tests;
