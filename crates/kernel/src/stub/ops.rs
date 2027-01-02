//! The stub build's modelling operations and reads the solidcore build names at the crate root
//! but kernel-api's families do not hold yet (`docs/design/kernel-layer.md` §3, "The acceptance
//! test"): each under the solidcore build's name and signature, so a caller compiles in both
//! builds. An operation refuses with the words "this build has no geometry kernel"; a read that
//! cannot refuse answers a value no caller takes for an answer ([`super::unanswered`]).

use solidcraft_kernel_api::body_values::Penetration;
use solidcraft_kernel_api::history::History;
use solidcraft_kernel_api::op_values::{
    Boundary, ClosedLoftSection, Frame, LoftEndFrame, LoftPoint, LoftShape, LoftShown, RadiusSpline, SpaceLoftPoint, SpaceLoftSection, Taper,
};
use solidcraft_kernel_api::picks::EdgeSought;
use solidcraft_kernel_api::record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel_api::{
    BoolOp, ChamferSide, Continuity, DomeShape, DraftCorner, FilletTurn, FirstFace, FurtherSide, Mesh, RailFit, ShortSides, SweepOrientation,
    TrimKeep,
};

use super::body::{Body, SplitTool, refused};
use super::unanswered;
use crate::{PathSeg, PointPath, PointPiece, RegionWithHistory, Result, SweepOptions};

/// Distance to the first solid along a ray.
///
/// # Errors
/// Always, in the stub build.
pub fn first_support_distance<'a>(_solids: impl IntoIterator<Item = &'a Body>, _origin: Vec3, _direction: Vec3) -> Result<Option<f64>> {
    refused("distance to a support")
}

/// Whether a run supported just inside a curve leaves the part at its tip.
///
/// # Errors
/// Always, in the stub build.
pub fn leaves_support_edge<'a>(_solids: impl IntoIterator<Item = &'a Body>, _probes: cad_geom::plane_geom::EdgeRunProbes) -> Result<bool> {
    refused("edge support")
}

/// Fit tools outside the supports and unite them.
///
/// # Errors
/// Always, in the stub build.
pub fn trim_and_union<T, S, E: From<crate::KernelError>>(
    _tools: Vec<T>,
    _supports: &[S],
    _cut: impl FnMut(&T, &S) -> std::result::Result<Option<T>, E>,
    _consumed: impl FnOnce(usize, &S) -> E,
    _unite: impl FnOnce(&[&T]) -> std::result::Result<T, E>,
) -> std::result::Result<Option<T>, E> {
    refused("trim and union").map_err(E::from)
}

/// `body` with the corner at each vertex of `vertices` cut off by the plane through the points
/// `distances` along its three straight edges.
///
/// # Errors
/// Always, in the stub build.
pub fn chamfer_vertices(_body: &Body, _vertices: &[Vec3], _distances: [f64; 3]) -> Result<Body> {
    refused("chamfer vertices")
}

/// Chord-length fillet: each edge rounded so that the blend is `chord` wide across, from contact
/// to contact at every station, its radius following the face angle along the edge.
///
/// # Errors
/// Always, in the stub build.
pub fn fillet_chord(_body: &Body, _edges: &[Vec3], _chord: f64) -> Result<Body> {
    refused("fillet chord")
}

/// [`fillet_chord`], with the picks whose edges a larger round removed whole.
///
/// # Errors
/// Always, in the stub build.
pub fn fillet_chord_removing(_body: &Body, _edges: &[Vec3], _chord: f64) -> Result<(Body, Vec<Vec3>)> {
    refused("fillet chord")
}

/// Curvature-continuous (G2) fillets of the edges nearest `edges`.
///
/// # Errors
/// Always, in the stub build.
pub fn fillet_g2(_body: &Body, _edges: &[Vec3], _radius: f64) -> Result<Body> {
    refused("fillet g2")
}

/// `crate::fillet` whose corners where three or more rounded edges meet are G2 patches, set
/// back as `setbacks` says.
///
/// # Errors
/// Always, in the stub build.
pub fn fillet_g2_corners(_body: &Body, _edges: &[Vec3], _radius: f64, _setbacks: &[(Vec3, f64)]) -> Result<Body> {
    refused("fillet g2 corners")
}

/// [`fillet_g2_corners`], with the picks whose edges a larger round removed whole.
///
/// # Errors
/// Always, in the stub build.
pub fn fillet_g2_corners_removing(_body: &Body, _edges: &[Vec3], _radius: f64, _setbacks: &[(Vec3, f64)]) -> Result<(Body, Vec<Vec3>)> {
    refused("fillet g2 corners")
}

/// `fillet_g2` (curvature-continuous sections) whose corners where three or more rounded edges
/// meet are G2 patches, as `fillet_g2_corners` builds them, with the picks whose edges a larger
/// round removed whole.
///
/// # Errors
/// Always, in the stub build.
pub fn fillet_g2_with_g2_corners_removing(_body: &Body, _edges: &[Vec3], _radius: f64, _setbacks: &[(Vec3, f64)]) -> Result<(Body, Vec<Vec3>)> {
    refused("fillet g2 with g2 corners")
}

/// A tangent conic fillet of the edges nearest `edges` with a setback on each adjacent face.
///
/// # Errors
/// Always, in the stub build.
pub fn fillet_two_distances(_body: &Body, _edges: &[Vec3], _distances: [f64; 2], _flip: bool) -> Result<Body> {
    refused("fillet two distances")
}

/// An equal chamfer of the edges nearest to the given points.
///
/// # Errors
/// Always, in the stub build.
pub fn chamfer(_body: &Body, _edges: &[Vec3], _distance: f64) -> Result<Body> {
    refused("chamfer")
}

/// `chamfer`, and where a single concave chamfer runs off the flat face it rolls on, that face
/// carried on.
///
/// # Errors
/// Always, in the stub build.
pub fn chamfer_carrying_face(_body: &Body, _edges: &[Vec3], _distance: f64) -> Result<Body> {
    refused("chamfer carrying face")
}

/// A chamfer with different setbacks on the two faces of each edge: `d1` along the first face
/// (the one facing up most, the other with `flip`), the second side by distance or angle.
///
/// # Errors
/// Always, in the stub build.
pub fn chamfer_sides(_body: &Body, _edges: &[Vec3], _d1: f64, _side: ChamferSide, _flip: bool) -> Result<Body> {
    refused("chamfer sides")
}

/// `chamfer_sides`, carrying a flat face on as `chamfer_carrying_face`.
///
/// # Errors
/// Always, in the stub build.
pub fn chamfer_sides_carrying_face(_body: &Body, _edges: &[Vec3], _d1: f64, _side: ChamferSide, _first: impl Into<FirstFace>) -> Result<Body> {
    refused("chamfer sides carrying face")
}

/// Tilt the faces near `faces` by `angle` about their line on the neutral plane, so that they
/// lean in (positive angle) going along `pull`.
///
/// # Errors
/// Always, in the stub build.
pub fn draft(_b: &Body, _faces: &[Vec3], _neutral: &Plane, _pull: Vec3, _angle: f64) -> Result<Body> {
    refused("draft")
}

/// Tilt the faces of `b` at indices `faces` by `angle` about their line on the neutral plane, as
/// [`draft`] tilts the faces near points.
///
/// # Errors
/// Always, in the stub build.
pub fn draft_faces(_b: &Body, _faces: &[usize], _neutral: &Plane, _pull: Vec3, _angle: f64) -> Result<Body> {
    refused("draft faces")
}

/// `region` extruded `length` along `dir_sign` × the plane's normal with its sides sloping by
/// `taper` (radians), sharp corners closed as `corner` says.
///
/// # Errors
/// Always, in the stub build.
pub fn extrude_tapered(_plane: &Plane, _region: &Region2, _length: f64, _dir_sign: f64, _taper: f64, _corner: DraftCorner) -> Result<Body> {
    refused("extrude tapered")
}

/// `extrude_tapered` from `from` to `to`, the region being the section at 0, standing straight
/// for `foot` above `from` before the sides slope (`Taper`).
///
/// # Errors
/// Always, in the stub build.
pub fn extrude_tapered_between(
    _plane: &Plane,
    _region: &Region2,
    _from: f64,
    _to: f64,
    _foot: f64,
    _dir_sign: f64,
    _taper: f64,
    _corner: DraftCorner,
) -> Result<Body> {
    refused("extrude tapered between")
}

/// `extrude` with each run of profile lines that continue one another in a straight line swept
/// into one side face, and each run of free-form segments that `one_curve` says are pieces of one
/// curve swept as that curve into one wall (`ExtrudeSides::Whole`). For the Extrude feature;
/// other builders keep a face per segment.
///
/// # Errors
/// Always, in the stub build.
pub fn extrude_whole_sides(
    _plane: &Plane,
    _regions: &[Region2],
    _start: f64,
    _end: f64,
    _one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Vec<Body>> {
    refused("extrude whole sides")
}

/// Constant-radius fillet of the edges nearest to the given points. A radius too large for the
/// faces around the edges is refused with `crate::KernelError::TooLarge` (`crate::fillet_max`
/// finds the largest that works).
///
/// # Errors
/// Always, in the stub build.
pub fn fillet(_body: &Body, _edges: &[Vec3], _radius: f64) -> Result<Body> {
    refused("fillet")
}

/// The fillet of each edge at its own radius (`radii` in `edges`' order), in one blend.
///
/// # Errors
/// Always, in the stub build.
pub fn fillet_each(_body: &Body, _edges: &[Vec3], _radii: &[f64], _turn: FilletTurn) -> Result<Body> {
    refused("fillet each")
}

/// `fillet`, its rounds turning at side edges as `turn` says, with the picks whose edges are
/// gone: where some rounds overflow their faces those are built first, and a picked edge one of
/// them removes whole is not rounded; a single concave round running off the flat face it rolls
/// on carries that face on.
///
/// # Errors
/// Always, in the stub build.
pub fn fillet_removing(_body: &Body, _edges: &[Vec3], _radius: f64, _turn: FilletTurn) -> Result<(Body, Vec<Vec3>)> {
    refused("fillet removing")
}

/// Constant-radius rounds set back from the corners at the vertices nearest each point by its
/// distance, with a patch between the rounds there.
///
/// # Errors
/// Always, in the stub build.
pub fn fillet_setback(_body: &Body, _edges: &[Vec3], _radius: f64, _setbacks: &[(Vec3, f64)]) -> Result<Body> {
    refused("fillet setback")
}

/// A loft through closed loops (`sections`, in order), each segment a curve of its own.
///
/// # Errors
/// Always, in the stub build.
pub fn loft(_sections: &[(Plane, Loop2)]) -> Result<Body> {
    refused("loft")
}

/// A loft through regions with matching hole counts: hole walls are built alongside the outline
/// and share the end caps.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_regions(_sections: &[(Plane, Region2)]) -> Result<Body> {
    refused("loft regions")
}

/// A solid from a planar loop of straight segments to an apex point off its plane (a pyramid).
///
/// # Errors
/// Always, in the stub build.
pub fn loft_to_point(_plane: &Plane, _lp: &Loop2, _apex: Vec3) -> Result<Body> {
    refused("loft to point")
}

/// A loft through two or more closed planar `sections` closing at `apex` past the last.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_sections_to_point(
    _sections: &[(Plane, Loop2)],
    _joins: &[bool],
    _apex: Vec3,
    _rails: &[Vec<Vec3>],
    _fit: RailFit,
    _point_first: bool,
) -> Result<Body> {
    refused("loft through sections to a point")
}

/// `loft_to_point` with a tangent tip: the solid closes in a dome instead of a point, its walls
/// reaching the apex tangent to the plane through it parallel to `plane`.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_to_point_tangent(_plane: &Plane, _lp: &Loop2, _apex: Vec3) -> Result<Body> {
    refused("loft to point tangent")
}

/// `loft_to_point` following 1…`MAX_LOFT_RAILS` guide `rails` (polylines from the loop
/// to the apex), `fit` saying how one or two reshape the section on the way. Without rails, the
/// plain loft to a point.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_to_point_with_rails(_plane: &Plane, _lp: &Loop2, _apex: Vec3, _rails: &[Vec<Vec3>], _fit: RailFit) -> Result<Body> {
    refused("loft to point with rails")
}

/// Whether the material of the solids `parts`, placed in one frame, is its own mirror image in
/// the plane through `origin` square to `normal` (`Modelling::mirror_symmetric`): `None` where
/// the kernel does not decide it.
///
/// # Errors
/// Always, in the stub build.
pub fn mirror_symmetric(_parts: &[&Body], _origin: Vec3, _normal: Vec3) -> Result<Option<bool>> {
    refused("mirror symmetric")
}

/// `regions` on `plane`, turned by `angle` (radians) about the axis through `axis_origin` along
/// `axis_dir` (plane coordinates).
///
/// # Errors
/// Always, in the stub build.
pub fn revolve(_plane: &Plane, _regions: &[Region2], _axis_origin: Vec2, _axis_dir: Vec2, _angle: f64) -> Result<Vec<Body>> {
    refused("revolve")
}

/// `revolve` with contiguous pieces of the same circle joined before turning each profile.
///
/// # Errors
/// Always, in the stub build.
pub fn revolve_joining_arcs(_plane: &Plane, _regions: &[Region2], _axis_origin: Vec2, _axis_dir: Vec2, _angle: f64) -> Result<Vec<Body>> {
    refused("revolve joining arcs")
}

/// `revolve_joining_arcs` and `revolve_whole_sides` at once: contiguous pieces of one circle
/// joined, and each run of free-form segments that `one_curve` says are pieces of one curve turned
/// as that curve into one face (`RevolveSides::JoinArcsAndFreeForm`). For the Revolve feature.
///
/// # Errors
/// Always, in the stub build.
pub fn revolve_joining_arcs_and_curves(
    _plane: &Plane,
    _regions: &[Region2],
    _axis_origin: Vec2,
    _axis_dir: Vec2,
    _angle: f64,
    _one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Vec<Body>> {
    refused("revolve joining arcs and curves")
}

/// `revolve`, as the whole revolution's form where the angle is a full turn.
///
/// # Errors
/// Always, in the stub build.
pub fn revolve_whole(_plane: &Plane, _regions: &[Region2], _axis_origin: Vec2, _axis_dir: Vec2, _angle: f64) -> Result<Vec<Body>> {
    refused("revolve whole")
}

/// `revolve` with each run of free-form segments that `one_curve` says are pieces of one curve
/// turned as that curve into one face (`RevolveSides::JoinFreeForm`).
///
/// # Errors
/// Always, in the stub build.
pub fn revolve_whole_sides(
    _plane: &Plane,
    _regions: &[Region2],
    _axis_origin: Vec2,
    _axis_dir: Vec2,
    _angle: f64,
    _one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Vec<Body>> {
    refused("revolve whole sides")
}

/// A sphere.
///
/// # Errors
/// Always, in the stub build.
pub fn sphere(_center: Vec3, _radius: f64) -> Result<Body> {
    refused("sphere")
}

/// Split a body into the closed parts on either side of a tool, those on its back first; a body
/// the tool misses or only nicks comes back whole. Each part's history is over `[body]`.
///
/// # Errors
/// Always, in the stub build.
pub fn split_body(_body: &Body, _tool: &SplitTool) -> Result<Vec<Body>> {
    refused("split body")
}

/// Split a body with a plane: the parts on the positive and the negative side of the plane
/// (only the non-empty ones).
///
/// # Errors
/// Always, in the stub build.
pub fn split_by_plane(_body: &Body, _plane: &Plane) -> Result<Vec<Body>> {
    refused("split by plane")
}

/// Split a body with faces of another body exactly as they are, never extended: `faces` (in
/// `sheet`'s face order) and `face` are the tool, `face` gives the sides. Refused unless they cut
/// it into closed solids.
///
/// # Errors
/// Always, in the stub build.
pub fn split_body_by_faces(_body: &Body, _sheet: &Body, _face: usize, _faces: &[usize]) -> Result<Vec<Body>> {
    refused("split body by faces")
}

/// Split the given faces (indices in `body`'s face order) where the tool meets them, with the
/// body face each face of the result came from (in face order).
///
/// # Errors
/// Always, in the stub build.
pub fn split_faces_with_map(_body: &Body, _faces: &[usize], _tool: &SplitTool) -> Result<(Body, Vec<usize>)> {
    refused("split faces")
}

/// [`split_faces_with_map`] without the map.
///
/// # Errors
/// Always, in the stub build.
pub fn split_faces(_body: &Body, _faces: &[usize], _tool: &SplitTool) -> Result<Body> {
    refused("split faces")
}

/// `split_faces_with_map`, except that a listed face the tool misses is left whole and named
/// in the third value instead of refusing the split; a tool that misses them all is refused. A
/// body a held kernel keeps is split by that kernel the same way; a kernel that does not leave
/// missed faces whole splits every listed face or refuses.
///
/// # Errors
/// Always, in the stub build.
pub fn split_faces_where_crossed(_body: &Body, _faces: &[usize], _tool: &SplitTool) -> Result<(Body, Vec<usize>, Vec<usize>)> {
    refused("split faces where crossed")
}

/// The swept volume of `b` under `motion`: everything it passes through as a slide, a turn or a
/// screw carries it.
///
/// # Errors
/// Always, in the stub build.
pub fn swept_volume(_b: &Body, _motion: &solidcraft_kernel_api::sweep::SolidMotion) -> Result<Body> {
    refused("swept volume")
}

/// [`swept_volume`] where the kernel joins it directly.
///
/// # Errors
/// Always, in the stub build.
pub fn swept_volume_direct(_b: &Body, _motion: &solidcraft_kernel_api::sweep::SolidMotion) -> Result<Body> {
    refused("swept volume")
}

/// Bodies that together are [`swept_volume`], not joined.
///
/// # Errors
/// Always, in the stub build.
pub fn swept_parts(_b: &Body, _motion: &solidcraft_kernel_api::sweep::SolidMotion) -> Result<Vec<Body>> {
    refused("swept volume")
}

/// Sweep a planar region along a chain of path segments, keeping the profile perpendicular to
/// the path; at sharp corners the walls meet in mitres.
///
/// # Errors
/// Always, in the stub build.
pub fn sweep(_plane: &Plane, _region: &Region2, _path: &[PathSeg]) -> Result<Body> {
    refused("sweep")
}

/// Everything a body passes through as it is carried along a path without turning.
///
/// # Errors
/// Always, in the stub build.
pub fn swept_volume_along(_b: &Body, _path: &[PathSeg]) -> Result<Body> {
    refused("swept volume")
}

/// How a smooth sweep's ends finish, cad-geom's, as the solidcore build names it.
pub use cad_geom::carried::PathEnd;

/// Sweep a planar region along a smooth path as one solid of few faces, as the solidcore build's.
///
/// # Errors
/// Always, in the stub build.
pub fn sweep_smooth(_plane: &Plane, _region: &Region2, _path: &[PathSeg], _tolerance: f64, _ends: [PathEnd; 2]) -> Result<Option<Body>> {
    refused("smooth sweep")
}

/// Sweep a planar region's outer loop along a helix about `axis` through `axis_origin`: `turns`
/// revolutions (right-handed about `axis`), rising `pitch` per turn, the profile keeping its
/// attitude to the axis as a screw motion does.
///
/// # Errors
/// Always, in the stub build.
pub fn sweep_helix(_plane: &Plane, _region: &Region2, _axis_origin: Vec3, _axis: Vec3, _pitch: f64, _turns: f64) -> Result<Body> {
    refused("sweep helix")
}

/// `sweep_helix` with the profile moved off the axis as it turns, `offset` piecewise linear
/// through `law`'s (turn, offset) pairs; `continuous_flanks` joins the spline walls across
/// cylinder seams.
///
/// # Errors
/// Always, in the stub build.
pub fn sweep_helix_radial(
    _plane: &Plane,
    _region: &Region2,
    _axis_origin: Vec3,
    _axis: Vec3,
    _pitch: f64,
    _turns: f64,
    _law: &[(f64, f64)],
    _continuous_flanks: bool,
) -> Result<Body> {
    refused("sweep helix radial")
}

/// A ring torus about the z axis through `center`; needs `major > minor > 0`.
///
/// # Errors
/// Always, in the stub build.
pub fn torus(_center: Vec3, _major: f64, _minor: f64) -> Result<Body> {
    refused("torus")
}

/// Rotate one face's support about `axis` through `origin` by `angle` radians, then translate
/// it. The neighbouring faces extend or trim to meet it.
///
/// # Errors
/// Always, in the stub build.
pub fn transform_face(_b: &Body, _at: Vec3, _translate: Vec3, _origin: Vec3, _axis: Vec3, _angle: f64) -> Result<Body> {
    refused("transform face")
}

/// A surface body trimmed by a tool, keeping what `keep` says. Each kept face is the face it is
/// a piece of (its history is over `[body]`).
///
/// # Errors
/// Always, in the stub build.
pub fn trim_keep(_body: &Body, _tool: &SplitTool, _keep: TrimKeep) -> Result<Body> {
    refused("trim keep")
}

/// The wedge of the axis-aligned box `size` from `corner`. Its face at y = `size.y` spans x in
/// `top_x` and z in `top_z`, each `[low, high]` measured from `corner`; a span past the box flares
/// that face outward, and a collapsed span makes it an edge (`Primitive::Wedge`).
///
/// # Errors
/// Always, in the stub build.
pub fn wedge(_corner: Vec3, _size: Vec3, _top_x: [f64; 2], _top_z: [f64; 2]) -> Result<Body> {
    refused("wedge")
}

/// Centroids of `tool`'s planar faces that lie back to back on a planar face of `target`; `None`
/// where either record doesn't convert or the kernel fails. Bodies are a kernel's, so the stub
/// build, which has none, has no such call.
///
/// Unanswered in the stub build (`super::unanswered`).
#[must_use]
pub fn flush_contact_points(_target: &Body, _tool: &Body) -> Option<Vec<[f64; 3]>> {
    unanswered("flush_contact_points", None)
}

/// A surface extruded from chains of sketch segments on `plane` from `start` to `end` along its
/// normal.
///
/// # Errors
/// Always, in the stub build.
pub fn extrude_sheet(_plane: &Plane, _chains: &[Vec<Seg2>], _start: f64, _end: f64) -> Result<Body> {
    refused("extrude sheet")
}

/// `extrude_sheet` with each run of segments that `one_curve` says are pieces of one curve
/// swept into one face.
///
/// # Errors
/// Always, in the stub build.
pub fn extrude_sheet_whole_curves(
    _plane: &Plane,
    _chains: &[Vec<Seg2>],
    _start: f64,
    _end: f64,
    _one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Body> {
    refused("extrude sheet whole curves")
}

/// A surface turned from chains of sketch segments on `plane` about the axis through
/// `axis_origin` along `axis_dir`, from `start` round `sweep` (radians).
///
/// # Errors
/// Always, in the stub build.
pub fn revolve_sheet(_plane: &Plane, _chains: &[Vec<Seg2>], _axis_origin: Vec2, _axis_dir: Vec2, _start: f64, _sweep: f64) -> Result<Body> {
    refused("revolve sheet")
}

/// `revolve_sheet` as designs saved before it faced its faces built it
///.
///
/// # Errors
/// Always, in the stub build.
pub fn revolve_sheet_legacy_sides(
    _plane: &Plane,
    _chains: &[Vec<Seg2>],
    _axis_origin: Vec2,
    _axis_dir: Vec2,
    _start: f64,
    _sweep: f64,
) -> Result<Body> {
    refused("revolve sheet legacy sides")
}

/// `revolve_sheet` with each run of segments that `one_curve` says are pieces of one curve
/// turned into one face.
///
/// # Errors
/// Always, in the stub build.
pub fn revolve_sheet_whole_curves(
    _plane: &Plane,
    _chains: &[Vec<Seg2>],
    _axis_origin: Vec2,
    _axis_dir: Vec2,
    _start: f64,
    _sweep: f64,
    _one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Body> {
    refused("revolve sheet whole curves")
}

/// A blend surface between edge chains of two bodies, sewn to them when `stitch` says, with the
/// largest gap left at its boundaries.
///
/// # Errors
/// Always, in the stub build.
pub fn blend_between(
    _a: &Body,
    _picks_a: &[Vec3],
    _b: &Body,
    _picks_b: &[Vec3],
    _orders: [Continuity; 2],
    _crown: [f64; 2],
    _align: Option<[Vec3; 2]>,
    _seam: Option<[Vec3; 2]>,
    _samples: usize,
    _stitch: bool,
) -> Result<(Body, f64)> {
    refused("blend between")
}

/// A body's faces as a surface body.
///
/// # Errors
/// Always, in the stub build.
pub fn as_surface(_body: &Body) -> Result<Body> {
    refused("as surface")
}

/// The closed shells of a surface body round material again.
///
/// # Errors
/// Always, in the stub build.
pub fn fill_closed_shells(_body: &Body) -> Result<Body> {
    refused("fill closed shells")
}

/// Faces of a body, picked by points on them, copied out as a surface body.
///
/// # Errors
/// Always, in the stub build.
pub fn copy_faces(_body: &Body, _at: &[Vec3]) -> Result<Body> {
    refused("copy faces")
}

/// One rim of `body` closed on `support`'s face `face`, to `tolerance`
///.
///
/// # Errors
/// Always, in the stub build.
pub fn patch_edges_on_face(_body: &Body, _at: &[Vec3], _support: &Body, _face: usize, _tolerance: f64) -> Result<Body> {
    refused("patch edges on face")
}

/// A body with the faces `faces` (indices in its face order) taken away and the gap left open
///.
///
/// # Errors
/// Always, in the stub build.
pub fn remove_faces(_body: &Body, _faces: &[usize]) -> Result<Body> {
    refused("remove faces")
}

/// A surface body with the picked faces turned over.
///
/// # Errors
/// Always, in the stub build.
pub fn reverse_faces(_body: &Body, _at: &[Vec3]) -> Result<Body> {
    refused("reverse faces")
}

/// Surface bodies sewn along edges that coincide within `tol`.
///
/// # Errors
/// Always, in the stub build.
pub fn stitch(_bodies: &[&Body], _tol: f64) -> Result<Body> {
    refused("stitch")
}

/// Sheets sewn along edges that coincide within `tol`.
///
/// # Errors
/// Always, in the stub build.
pub fn stitch_sheets(_bodies: &[&Body], _tol: f64) -> Result<Body> {
    refused("stitch")
}

/// [`stitch`], the faces numbered by the rank of the body each came from.
///
/// # Errors
/// Always, in the stub build.
pub fn stitch_ranked(_bodies: &[&Body], _tol: f64, _rank: &[usize]) -> Result<Body> {
    refused("stitch")
}

/// The body each face of `bodies`, sewn, comes from.
///
/// # Errors
/// Always, in the stub build.
pub fn stitch_order(_bodies: &[&Body], _tol: f64) -> Result<Option<Vec<usize>>> {
    refused("stitch")
}

/// Sew for the explicit Sew command.
///
/// # Errors
/// This kernel cannot sew bodies.
pub fn stitch_at_requested_tolerance(_bodies: &[&Body], _tol: f64) -> Result<Body> {
    refused("stitch")
}

/// Sew for the explicit Sew command, its sheets facing one way across a seam.
///
/// # Errors
/// This kernel cannot sew bodies.
pub fn stitch_sheets_at_requested_tolerance(_bodies: &[&Body], _tol: f64) -> Result<Body> {
    refused("stitch")
}

/// Surface bodies sewn into one that stays a surface where its shells close.
///
/// # Errors
/// Always, in the stub build.
pub fn stitch_as_surface(_bodies: &[&Body], _tol: f64, _requested: bool, _one_way: bool) -> Result<Body> {
    refused("stitch")
}

/// A body's faces taken apart: each picked face its own surface body, and the faces left, if
/// any, one surface body.
///
/// # Errors
/// Always, in the stub build.
pub fn unstitch(_body: &Body, _at: &[Vec3]) -> Result<(Vec<Body>, Option<Body>)> {
    refused("unstitch")
}

/// A body opened along the picked edges, as solidcore's `surface_ops::unstitch_edges`.
///
/// # Errors
/// Always, in the stub build.
pub fn unstitch_edges(_body: &Body, _at: &[Vec3]) -> Result<(Vec<Body>, Option<Body>)> {
    refused("unstitch edges")
}

/// The point halfway along the edge each of `picks` takes, as a blend takes it (`blend_edges`),
/// one per pick and in their order: where a moved copy of the body finds the same edge again. A
/// pick itself need not: at the vertex two edges share (the halves of a rim a seam splits) it is
/// as near to each, and on a copy rounding takes either (#16934). The middle is on the edge's own
/// curve, at the middle of its parameter interval. Picks that find no edge are refused.
///
/// # Errors
/// Always, in the stub build.
pub fn blend_edge_middles(_body: &Body, _picks: &[Vec3]) -> Result<Vec<Vec3>> {
    refused("blend edge middles")
}

/// The edge each pick takes, as a blend takes it (an index in the body's edge order, the order
/// of its mesh's edges): the nearest, and at a vertex where a seam or a smooth join meets a sharp
/// edge (a cylinder's seam at its rim), the sharp edge. Picks that find no edge are refused.
///
/// # Errors
/// Always, in the stub build.
pub fn blend_edges(_body: &Body, _picks: &[Vec3]) -> Result<Vec<usize>> {
    refused("blend edges")
}

/// The edge a copied blend takes for each edge of `sought`, and the point to blend it at: the edge
/// through the point sought, or the one nearest across it that runs the same way. `None` where
/// there is no such edge.
///
/// # Errors
/// Always, in the stub build.
pub fn blend_edges_along(_body: &Body, _sought: &[EdgeSought]) -> Result<Vec<Option<(usize, Vec3)>>> {
    refused("blend edges")
}

/// `fillet_max` for each group of the edges that may limit each other's radius (sharing a
/// face or a vertex, directly or through other edges in the group), so a round that fits isn't
/// reduced for a tight edge elsewhere. The radius per edge (in `edges`' order) and the result,
/// `Ok(None)` when no radius fits. One radius for all (as `fillet_max`) when the groups,
/// each reduced to fit, are too large together, or there are too many to search (each search is
/// up to 22 fillets, and this runs in the live preview). Any failure other than a refusal as too
/// large is the error. `hint`: the largest radius the refusal of `radius` for all the edges named,
/// tried first when they are searched together.
///
/// # Errors
/// Always, in the stub build.
pub fn fillet_max_each(_body: &Body, _edges: &[Vec3], _radius: f64, _turn: FilletTurn, _hint: Option<f64>) -> Result<Option<(Vec<f64>, Body)>> {
    refused("fillet max each")
}

/// `fillet_max_each`, with the picks whose edges a larger, overflowing round removed whole at the
/// radii used: they are gone, so they are not rounded.
///
/// # Errors
/// Always, in the stub build.
pub fn fillet_max_each_removing(
    _body: &Body,
    _edges: &[Vec3],
    _radius: f64,
    _turn: FilletTurn,
    _hint: Option<f64>,
) -> Result<Option<(Vec<f64>, Body, Vec<Vec3>)>> {
    refused("fillet max each removing")
}

/// Two equal rounds on the edges of a step that use up its riser, built as a pair where
/// [`fillet_removing`] refuses them.
///
/// # Errors
/// Always, in the stub build.
pub fn paired_riser_rounds(
    _refused: crate::KernelError,
    _body: &Body,
    _edges: &[Vec3],
    _radius: f64,
    _turn: FilletTurn,
) -> Result<(Body, Vec<Vec3>)> {
    refused("paired riser rounds")
}

/// Whether each pick takes a smooth edge, as a blend takes it (`blend_edges`): its faces meet
/// tangentially all along it, so a blend of it is refused (there is nothing to round).
///
/// # Errors
/// Always, in the stub build.
pub fn smooth_picks(_body: &Body, _picks: &[Vec3]) -> Result<Vec<bool>> {
    refused("smooth picks")
}

/// `made` (a boundary surface) sewn into `target` along the edges they share: one body, a solid
/// when it closes the gap. Refused when they share no edge.
///
/// # Errors
/// Always, in the stub build.
pub fn boundary_join(_target: &Body, _made: &Body) -> Result<Body> {
    refused("boundary join")
}

/// The edges of `body` a path, rail or boundary pick of edges `edges` (the record's edge indices,
/// which are the display's) stands for with its curve chain: the picked edges (each once, in
/// order), then every edge that continues one of them within `angle` radians at a shared vertex,
/// and so on, stopping at a branch (`solidcore_ops::tangent::curve_chain_ordered`). Unlike a
/// blend's chain (`crate::tangent_chain_edges`) the faces play no part.
///
/// # Errors
/// Always, in the stub build.
pub fn curve_chain_of_edges(_body: &Body, _edges: &[usize], _angle: f64) -> Result<Vec<usize>> {
    refused("curve chain of edges")
}

/// The open loop edge `edge` of `body` lies on: every edge of one face running on from it round to
/// it again. Never in the stub build, which has no record to walk: a pick takes the edge alone.
pub fn open_loop_of_edge(_body: &Body, _edge: usize) -> Option<Vec<usize>> {
    None
}

/// Choose the per-profile axis sign whose positive rotation follows the sketch normal.
///
/// # Errors
/// Always, in the stub build.
pub fn canonical_revolve_axis(_plane: &Plane, _region: &Region2, _axis_origin: Vec2, _axis_dir: Vec2) -> Result<Vec3> {
    refused("canonical revolve axis")
}

/// Where the line along `sketch`'s normal through `point` meets `plane`, as a level along that
/// normal (`solidcore_ops::prism::level_on_plane`).
///
/// # Errors
/// Always, in the stub build.
pub fn level_on_plane(_sketch: &Plane, _point: Vec3, _plane: &Plane) -> Result<f64> {
    refused("level on plane")
}

/// Offset every segment of a loop to its right by `d` (outward for a region's outer loop and
/// holes alike), each segment as one of the same kind (`None`: a line the offset swallows, whose
/// neighbours now meet at one point). Loops of arcs on one circle, and loops of lines, arcs and
/// free curves (spline and conic pieces, such as the outlines of text) where the arcs meet their
/// neighbours tangentially are supported.
///
/// # Errors
/// Always, in the stub build.
pub fn offset_loop(_lp: &Loop2, _d: f64) -> Result<Vec<Option<Seg2>>> {
    refused("offset loop")
}

/// The path as a polyline: its first point, then each segment's points (arcs within 0.01 mm of
/// their chords).
///
/// # Errors
/// Always, in the stub build.
pub fn path_polyline(_path: &[PathSeg]) -> Result<Vec<Vec3>> {
    refused("path polyline")
}

/// [`path_polyline`] with exact interior crossings on `planes`.
///
/// # Errors
/// Always, in the stub build.
pub fn path_polyline_at_planes(_path: &[PathSeg], _planes: &[(Vec3, Vec3)]) -> Result<Vec<Vec3>> {
    refused("path polyline")
}

/// The least and the most of `to`'s level above `sketch` less `from`'s over the profiles' outer
/// loops (`solidcore_ops::prism::plane_gap`).
///
/// # Errors
/// Always, in the stub build.
pub fn plane_gap(_sketch: &Plane, _from: &Plane, _to: &Plane, _regions: &[Region2]) -> Result<(f64, f64)> {
    refused("plane gap")
}

/// `plane` moved by `by` along `sketch`'s normal (`solidcore_ops::prism::plane_raised`).
///
/// # Errors
/// Always, in the stub build.
pub fn plane_raised(_sketch: &Plane, _plane: &Plane, _by: f64) -> Result<Plane> {
    refused("plane raised")
}

/// The least and the most level of `plane` above `sketch` over the profiles' outer loops
/// (`solidcore_ops::prism::plane_rise`).
///
/// # Errors
/// Always, in the stub build.
pub fn plane_rise(_sketch: &Plane, _plane: &Plane, _regions: &[Region2]) -> Result<(f64, f64)> {
    refused("plane rise")
}

/// The solid of revolution about the line through `at` along `dir` of the profile `pts`, each point
/// as (distance from the axis, height above `at` against `dir`). Nothing when no solid can be made.
///
/// Unanswered in the stub build (`super::unanswered`).
#[must_use]
pub fn revolve_about_axis(_at: Vec3, _dir: Vec3, _pts: &[[f64; 2]]) -> Vec<Body> {
    unanswered("revolve_about_axis", Vec::new())
}

/// Which side of `from` and of `to` holds what lies between them along `travel`, `true` for the
/// side each plane's normal points to (`solidcore_ops::prism::slab_sides`).
///
/// # Errors
/// Always, in the stub build.
pub fn slab_sides(_travel: Vec3, _from: &Plane, _to: &Plane) -> Result<(bool, bool)> {
    refused("slab sides")
}

/// Delete faces (indices in the body's face order, as in its mesh's `tri_face`) and heal the
/// gap by extending the neighbours. The result's history is over `[body]`.
///
/// # Errors
/// Always, in the stub build.
pub fn delete_faces(_body: &Body, _faces: &[usize]) -> Result<Body> {
    refused("delete faces")
}

/// Run `run` (a [`delete_faces`] or a grown Delete Face) knowing the bodies before earlier
/// features: the stub build has no kernel to undo a later round with them, so it runs `run` as it
/// is, and the deletes in it refuse.
pub fn knowing_earlier_bodies<R>(before: Vec<Option<(usize, Body)>>, run: impl FnOnce() -> R) -> R {
    let _ = before;
    run()
}

/// The dome of `height` on face `face` of `b` (a face index of the body's record): `shape` is
/// the cap's shape, and `reverse` would cut it into the body (refused until it is built).
///
/// # Errors
/// Always, in the stub build.
pub fn dome(_b: &Body, _face: usize, _height: f64, _shape: DomeShape, _reverse: bool) -> Result<Body> {
    refused("dome")
}

/// Whether a screw motion sweeps `region` on `plane` without folding over itself: about `axis`
/// through `axis_origin`, rising `pitch` per turn. Per radian of turn a point `r` from the axis
/// origin moves `k × r + (pitch / 2π) k`, so its speed across the plane, along the plane's unit
/// normal `n`, is `n · (k × r) + (pitch / 2π) (n · k)`: affine over the plane. While it keeps one
/// sign over the whole profile, every point of the profile leaves the plane on the same side and
/// the sweep is a solid (a plane across the axis: a twisted extrusion, each slice square to the axis
/// the profile turned, volume area × height; a plane parallel to the axis off it: volume
/// 2π · turns · area · the centroid's distance from the line in the plane nearest the axis).
/// Where it changes sign or reaches zero inside the profile, the profile sweeps back over
/// itself. A section in one half-plane through the axis is not tested here: there the speed is
/// the distance from the axis. Solidcore's test of that half-plane refuses a section that crosses
/// the axis on a plane through it, whose two sides' coils meet along the axis alone (#23808).
///
/// # Errors
/// Always, in the stub build.
pub fn require_unfolded_screw_section(_plane: &Plane, _region: &Region2, _axis_origin: Vec3, _axis: Vec3, _pitch: f64) -> Result<()> {
    refused("require unfolded screw section")
}

/// The isoparametric curve of face `face` of `body` through the point `at` on it, the pieces of
/// it inside the face, each as its exact record curve on its interval: along the surface's first
/// parameter (`along_u`; around a cylinder, cone, sphere or torus) or its second (along them).
/// On a B-spline surface the curve is the surface's row at the point's other parameter (each
/// control point the column through it evaluated there, exactly); on an analytic surface its
/// line or circle. The pieces are where the curve crosses the face's loops (their pcurves).
///
/// # Errors
/// Always, in the stub build.
pub fn iso_curves(_body: &Body, _face: usize, _at: Vec3, _along_u: bool) -> Result<Vec<(solidcraft_kernel_api::record::brep::Curve, [f64; 2])>> {
    refused("iso curves")
}

/// The most turns [`helix_curve`] makes, as in the solidcore build.
pub const HELIX_CURVE_MAX_TURNS: f64 = 124.0;

/// The helix `placement` describes, as its exact record curve on its knot interval.
///
/// # Errors
/// Always, in the stub build.
pub fn helix_curve(_placement: &cad_geom::helix::HelixPlacement) -> Result<(solidcraft_kernel_api::record::brep::Curve, [f64; 2])> {
    refused("helix curve")
}

/// A loft through `sections` (2…50 closed loops, in order) that follows `centerline`, a chain
/// of lines, arcs and splines meeting tangent that crosses the plane of every section once, in the
/// sections' order.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_along_centerline(_sections: &[(Plane, Loop2)], _centerline: &[PathSeg], _homogeneous_spacing: bool) -> Result<Body> {
    refused("loft along centerline")
}

/// The surface of a loft along a centerline, without its ends.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_sheet_along_centerline(_sections: &[(Plane, Loop2)], _centerline: &[PathSeg], _homogeneous_spacing: bool) -> Result<Body> {
    refused("surface loft along centerline")
}

/// Whether `rail` (a polyline) runs through the middle of every one of `sections` (closed loops
/// on their planes, in loft order) rather than along their outlines (T-5169): solidcore's
/// (`solidcore_ops::sweep::centerline::rail_through_middles`). Such a rail cannot guide the
/// loft, as it touches no section, but it is the loft's centerline.
///
/// Unanswered in the stub build (`super::unanswered`).
#[must_use]
pub fn loft_rail_runs_through_middles(_sections: &[(Plane, Loop2)], _rail: &[Vec3]) -> bool {
    unanswered("loft_rail_runs_through_middles", false)
}

/// The length along a loft section's outline polyline `points` at each of its points, from 0 at
/// the first, and whether it closes (solidcore's `solidcore_ops::sweep::loft_outline_lengths`).
///
/// Unanswered in the stub build (`super::unanswered`).
#[must_use]
pub fn loft_outline_lengths(_points: &[Vec3]) -> (Vec<f64>, bool) {
    unanswered("loft_outline_lengths", (Vec::new(), false))
}

/// The place along a loft section's outline polyline `points` (its length from the first point;
/// `lengths` as `loft_outline_lengths` gives them) of its point nearest `point` (solidcore's
/// `solidcore_ops::sweep::loft_outline_place`).
///
/// Unanswered in the stub build (`super::unanswered`).
#[must_use]
pub fn loft_outline_place(_points: &[Vec3], _lengths: &[f64], _point: Vec3) -> f64 {
    unanswered("loft_outline_place", f64::NAN)
}

/// The fraction (0 to 1) of a curve given as `pieces` of equal share nearest `point`, and how far
/// it is, searching piece `hint` alone where it is given (solidcore's
/// `solidcore_ops::sweep::profile_curve_fraction`). `None` for no pieces.
///
/// # Errors
/// Always, in the stub build.
pub fn profile_curve_fraction(_pieces: &[Seg2], _point: Vec2, _hint: Option<usize>) -> Result<Option<(f64, f64)>> {
    refused("profile curve fraction")
}

/// The point at `fraction` (0 to 1) of a curve given as `pieces` of equal share (solidcore's
/// `solidcore_ops::sweep::profile_curve_point`).
///
/// # Errors
/// Always, in the stub build.
pub fn profile_curve_point(_pieces: &[Seg2], _fraction: f64) -> Result<Vec2> {
    refused("profile curve point")
}

/// Rebuild the face of `body` picked by `faces` (points on it) so that its boundary nearest the
/// chain of `target`'s edges picked by `target_pick` takes that chain's place and repeats the
/// target's own shape along it up to `order` — position, tangent, curvature vector, and the
/// change of that curvature vector along the direction the match leaves in, or leaves the mirror
/// plane that chain lies in square (`seam`). The boundary
/// opposite keeps its place and the original surface's own frame, and the middle is shaped to
/// stay as close to the original surface as the conditions allow. Its history is over
/// `[body, target]`: the face is the body's face, modified; its edges are new. With it comes a
/// warning naming a trim at the kept side it could not keep. The body's other faces stay with
/// `keep_others`; without, the rebuilt face is alone.
///
/// # Errors
/// Always, in the stub build.
pub fn match_surface(
    _body: &Body,
    _faces: &[Vec3],
    _target: &Body,
    _target_pick: &[Vec3],
    _seam: solidcraft_kernel_api::op_values::MatchSeam,
    _turned_side: bool,
    _keep_others: bool,
) -> Result<(Body, Option<String>)> {
    refused("match surface")
}

/// Create a reduced copy using SolidCore's checked connectivity, without import-time welding.
/// Exact repeated facets are removed before simplification; closed results repaired by duplicate
/// removal use the outward-winding convention. Returns the mesh and its achieved triangle count;
/// it may exceed the target.
///
/// # Errors
/// Always, in the stub build.
pub fn reduce_mesh(_body: &Body, _target: usize) -> Result<(Body, usize)> {
    refused("reduce mesh")
}

/// As [`reduce_mesh`], also counting the exact zero-area facets dropped.
///
/// # Errors
/// Always, in the stub build.
pub fn reduce_mesh_with_cleanup(_body: &Body, _target: usize) -> Result<(Body, usize, usize)> {
    refused("reduce mesh")
}

/// Whether B-rep bodies `a` and `b` are apart: their exact boxes, each grown by twice its
/// record's tolerance (as `union_apart` takes them), do not meet. Never for a mesh body. The
/// way to skip work on bodies that cannot meet: a mesh's box is not the body's.
///
/// # Errors
/// Always, in the stub build.
pub fn apart(_a: &Body, _b: &Body) -> Result<bool> {
    refused("apart")
}

/// Depth of overlap of two placed B-reps. The stub kernel refuses the measurement.
pub fn penetration_at(
    _a: &Body,
    _a_frame: &[[f64; 4]; 4],
    _b: &Body,
    _b_frame: &[[f64; 4]; 4],
    _tol: f64,
    _remaining: &mut usize,
) -> Result<Penetration> {
    refused("penetration")
}

/// `body` cut by every one of `planes` at once, keeping what lies on the side each normal points away from (the
/// side `half_space` keeps with `positive` false): one boolean with their common region, made of boxes, where
/// cutting plane by plane would be one each. Planes its box lies wholly behind are passed over, and none left is no
/// boolean. Also the region cut with (`None` when no plane cut).
///
/// # Errors
/// Always, in the stub build.
pub fn behind_planes(_body: &Body, _planes: &[Plane]) -> Result<(Option<Body>, Option<Body>)> {
    refused("behind planes")
}

/// The part of a body on one side of a plane (`None` when nothing is there), and the tool it is
/// cut with: the part is the body's intersection with `half_box` (the tool), whose history it
/// carries, over the body and the box. The box's face in the plane, the part's cut face, is its
/// start cap on the positive side and its end cap on the negative side.
///
/// # Errors
/// Always, in the stub build.
pub fn half_space(_body: &Body, _plane: &Plane, _positive: bool) -> Result<(Option<Body>, Body)> {
    refused("half space")
}

/// [`half_space`] without returning the auxiliary half-space box.
///
/// # Errors
/// Always, in the stub build.
pub fn half_space_part(_body: &Body, _plane: &Plane, _positive: bool) -> Result<Option<Body>> {
    refused("half space")
}

/// [`half_space`] with a box sized from the body alone, so where the plane's origin sits does not
/// matter (revolve to a plane cuts with it).
///
/// # Errors
/// Always, in the stub build.
pub fn half_space_body_sized(_body: &Body, _plane: &Plane, _positive: bool) -> Result<(Option<Body>, Body)> {
    refused("half space")
}

/// The part of `body` inside the extruded section region. The prism is an auxiliary tool, so its
/// construction face roles are cleared before the intersection.
///
/// # Errors
/// Always, in the stub build.
pub fn intersect_prism(_body: &Body, _plane: &Plane, _region: &Region2, _start: f64, _end: f64) -> Result<Option<Body>> {
    refused("intersect prism")
}

/// Bodies the caller knows are apart (no two meet or touch), as one body of several pieces,
/// without any intersection work: `union_apart` without its check, for tools whose making
/// shows they are apart. Each face and edge of the result is its piece's own (its history over
/// `bodies`). `None` for fewer than two bodies or a mesh.
///
/// # Errors
/// Always, in the stub build.
pub fn join_apart(_bodies: &[Body]) -> Result<Option<Body>> {
    refused("join apart")
}

/// Candidate index pairs `[a, b]` (`a < b`) of `pieces` whose exact bounding boxes (each grown
/// by its record tolerance) meet, swept along x. Pieces whose exact bounds are unavailable or
/// non-finite are conservatively paired with every other piece.
///
/// Unanswered in the stub build (`super::unanswered`).
#[must_use]
pub fn overlapping_piece_pairs(_pieces: &[Body]) -> Vec<[usize; 2]> {
    unanswered("overlapping_piece_pairs", Vec::new())
}

/// `transform_matrix` for showing a body where an assembly places it (world placement).
///
/// # Errors
/// Always, in the stub build.
pub fn place_matrix(_body: &Body, _m: [[f64; 4]; 4]) -> Result<Body> {
    refused("place matrix")
}

/// The union of bodies when no two of them meet or touch, as one body of several pieces (see
/// `join_apart`); `None` when fewer than two are given, one is a mesh, or two of them are not
/// apart (their exact boxes, grown by the bodies' tolerances, overlap; two bodies whose vertex
/// boxes overlap are not apart without measuring the exact boxes).
///
/// # Errors
/// Always, in the stub build.
pub fn union_apart(_bodies: &[Body]) -> Result<Option<Body>> {
    refused("union apart")
}

/// The point a fraction `t` of the way along `path` (its segments end to end) by arc length, and
/// the unit direction of travel there: 0 is where the path starts, 1 where it ends. Each
/// segment's length and its point at a length are exact (`PathSeg::length`,
/// `PathSeg::along`): closed forms for lines and arcs, the arc-length parameter of a free-form
/// span. A `t` outside 0…1 is refused: the path does not go on past its ends.
///
/// # Errors
/// Always, in the stub build.
pub fn along_path(_path: &[PathSeg], _t: f64) -> Result<(Vec3, Vec3)> {
    refused("along path")
}

/// The record curve `c` on `[t0, t1]` as path segments (`edge_path`); the numbers are checked
/// first (they may come from a design file).
///
/// # Errors
/// Always, in the stub build.
pub fn curve_path(_c: &solidcraft_kernel_api::record::brep::Curve, _: [f64; 2]) -> Result<Vec<PathSeg>> {
    refused("curve path")
}

/// Edge `edge` of `body` (its index in the body's edge order) as the path segments that are its
/// curve exactly, from its start vertex to its end: a line, an arc, rational quadratic spans of
/// an ellipse, the lines of a polyline, the Bézier spans of a B-spline between its knots. An
/// intersection curve, which the record holds only as its surfaces and a leader near it, is
/// refused.
///
/// # Errors
/// Always, in the stub build.
pub fn edge_path(_body: &Body, _edge: usize) -> Result<Vec<PathSeg>> {
    refused("edge path")
}

/// The face `face` of `body` through `at` cut along `along` by the plane through `at` that holds
/// the face's normal there (its exact normal from the record) and `along`: SMLib's section curves
/// on that face, as record curves on their intervals.
///
/// # Errors
/// Always, in the stub build.
pub fn face_section_along(
    _body: &Body,
    _face: usize,
    _at: Vec3,
    _along: Vec3,
) -> Result<Vec<(solidcraft_kernel_api::record::brep::Curve, [f64; 2])>> {
    refused("face section along")
}

/// The sketch segments `segs` on `plane` projected along `direction` (pointing from them toward
/// the face) onto the face of `body` at `face_at`, as the record curves SMLib's projection makes
/// (one per piece of the projection that stays on the face), each on its interval.
///
/// # Errors
/// Always, in the stub build.
pub fn project_onto_face(
    _body: &Body,
    _face_at: Vec3,
    _plane: &Plane,
    _segs: &[Seg2],
    _direction: Vec3,
) -> Result<Vec<(solidcraft_kernel_api::record::brep::Curve, [f64; 2])>> {
    refused("project onto face")
}

/// The path spans `path` projected along `direction` onto the face of `body` at `face_at`.
///
/// # Errors
/// Always, in the stub build.
pub fn project_path_onto_face(
    _body: &Body,
    _face_at: Vec3,
    _path: &[PathSeg],
    _direction: Vec3,
) -> Result<Vec<(solidcraft_kernel_api::record::brep::Curve, [f64; 2])>> {
    refused("project onto face")
}

/// The path spans `path` dropped onto the face of `body` at `face_at` along its normal.
///
/// # Errors
/// Always, in the stub build.
pub fn drop_path_onto_face(_body: &Body, _face_at: Vec3, _path: &[PathSeg]) -> Result<Vec<(solidcraft_kernel_api::record::brep::Curve, [f64; 2])>> {
    refused("drop onto face")
}

/// One piece of a projection onto a face and its continuation past the face's edges, as the
/// solidcore build's `PastFace`.
#[derive(Debug, Clone, PartialEq)]
pub struct PastFace {
    /// The projection onto the face, cut at its edges.
    pub on_face: Vec<(solidcraft_kernel_api::record::brep::Curve, [f64; 2])>,
    /// Its continuation past the face's edges, where there is one.
    pub whole: Option<(solidcraft_kernel_api::record::brep::Curve, [f64; 2])>,
    /// The continuation stops short of the curve's end.
    pub cut: bool,
}

/// [`project_path_onto_face`] with each piece continued past the face's edges.
///
/// # Errors
/// Always, in the stub build.
pub fn project_past_face(_body: &Body, _face_at: Vec3, _path: &[PathSeg], _direction: Vec3) -> Result<Vec<PastFace>> {
    refused("project past face")
}

/// Whether the body hides the middle of a projected curve from the plane it was projected from.
///
/// # Errors
/// Always, in the stub build.
pub fn projection_hidden(
    _body: &Body,
    _face: usize,
    _source: &Plane,
    _piece: &(solidcraft_kernel_api::record::brep::Curve, [f64; 2]),
    _direction: Vec3,
    _on_source: f64,
) -> Result<bool> {
    refused("projection hidden")
}

/// The parameters inside `interval` where the record curve `curve` (a curve
/// [`project_onto_face`] made), seen along `direction`, turns back on itself: where it crosses
/// the outline of the face it lies on, seen that way.
///
/// # Errors
/// Always, in the stub build.
pub fn projection_folds(_curve: &solidcraft_kernel_api::record::brep::Curve, _interval: [f64; 2], _direction: Vec3) -> Result<Vec<f64>> {
    refused("projection folds")
}

/// A projected curve and where it turns back seen along the projection, as the solidcore build's
/// `Turning`.
#[derive(Debug, Clone, PartialEq)]
pub struct Turning {
    pub curve: solidcraft_kernel_api::record::brep::Curve,
    pub interval: [f64; 2],
    /// The parameters inside `interval` where it crosses the outline of the face's surface.
    pub turns: Vec<f64>,
}

/// [`project_onto_face`], each curve with its turns.
///
/// # Errors
/// Always, in the stub build.
pub fn project_onto_face_with_turns(_body: &Body, _face_at: Vec3, _path: &[PathSeg], _direction: Vec3) -> Result<Vec<Turning>> {
    refused("project onto face with turns")
}

/// A tool grown for a cut's clearance: the faces of the closed solid `b` (every face, or the
/// faces at the points `faces`) moved `distance` along their outward normals (negative: in), the
/// faces around them extended or trimmed to meet them. With `round`, each edge between two moved
/// faces that the move opens (convex for a tool grown, concave for one shrunk) is rounded with
/// that radius; a radius equal to the distance makes every point of a moved face's surround the
/// distance from the tool, as a rolling ball. A radius too large for the faces round an edge is
/// the fillet's refusal (`KernelError::TooLarge`).
///
/// # Errors
/// Always, in the stub build.
pub fn offset_tool(_b: &Body, _faces: Option<&[Vec3]>, _distance: f64, _round: Option<f64>) -> Result<Body> {
    refused("offset tool")
}

/// The depth margin the fill of the channel between `left` and `right` keeps from what a face
/// touches, solidcore's (`solidcore_ops::prism::fill_margin`): for a caller that compares walls
/// against the fill's own margin rather than computing it again.
///
/// # Errors
/// Always, in the stub build.
pub fn fill_margin(_left: &[Seg2], _right: &[Seg2]) -> Result<f64> {
    refused("fill margin")
}

/// The same planar boolean, with each result boundary's exact input sources alongside its
/// segments. Unknown sources remain unknown; callers must not use them as certified names.
///
/// # Errors
/// Always, in the stub build.
pub fn planar_regions_boolean_with_history(_a: &[Region2], _b: &[Region2], _op: BoolOp, _tolerance: f64) -> Result<Vec<RegionWithHistory>> {
    refused("planar regions boolean with history")
}

/// Round offset of planar regions. Always refused in the stub build.
pub fn offset_planar_regions(_regions: &[Region2], _distance: f64) -> Result<Vec<Region2>> {
    refused("planar round offset")
}

/// Grouped planar openings. Always refused in the stub build.
pub fn subtract_planar_openings(_base: &[Region2], _openings: &[Region2]) -> Result<(Vec<Region2>, usize)> {
    refused("grouped planar openings")
}

/// Circular buffer of a planar path. Always refused in the stub build.
pub fn buffer_planar_path(_segments: &[Seg2], _radius: f64) -> Result<Vec<Region2>> {
    refused("planar path buffer")
}

/// A split tool of 3D curves (`wires`, each its segments end to end) for the faces `faces` of
/// `body`: each swept along `along`, or with none along the mean normal of the faces at the curve
/// (at each of its sample points the normal at the nearest point of the nearest face,
/// `solidcore_ops::curve_sweep::sweep_direction`). Refused: no curves, a curve with no segments
/// or a point that is not finite, a zero direction, normals that cancel out, and a sweep that
/// lies in the face's tangent plane, or within 1° of it, at every sample of a curve (the sheet
/// would touch the face, or cross it too shallowly for where it crosses to be reliable,
/// `solidcore_ops::curve_sweep::ALONG_FACE`, for the curve's whole length).
///
/// # Errors
/// Always, in the stub build.
pub fn curves3d_tool(_body: &Body, _faces: &[usize], _wires: Vec<Vec<PathSeg>>, _along: Option<Vec3>) -> Result<SplitTool<'static>> {
    refused("curves3d tool")
}

/// `tool` with each closed 3D curve that lies on the faces `faces` of `body` cutting them along
/// itself only, not where its sweep meets them again; `None` where that changes no curve.
///
/// # Errors
/// Always, in the stub build.
pub fn curves3d_on_faces(_body: &Body, _faces: &[usize], _tool: &SplitTool<'static>) -> Result<Option<SplitTool<'static>>> {
    refused("curves3d on faces")
}

/// `tool`, a prism run on past the surface of `face` of `target`, cut at that surface carried on
/// past the face's edges (a plane without end, a cylinder, cone, sphere or torus along its
/// surface), keeping the pieces that start at `start`: no on-face test, as the whole profile ends
/// on the extended surface. `None` when a kept piece still has its end cap at `far`: the
/// surface does not cross the prism's path over some of the profile (a cone's apex side, a plane
/// running along the path), so that part has no end.
///
/// # Errors
/// Always, in the stub build.
pub fn face_split_extended(_tool: &Body, _target: &Body, _face: usize, _plane: &Plane, _start: f64, _far: f64) -> Result<Option<Vec<Body>>> {
    refused("face split extended")
}

/// `tool`, a prism through the surface of `face` of `target` (run on past it), cut at that
/// surface (extended) where it crosses it the way it does at `near`, a point of the face
/// (`split_at_facing_side`: on a cylinder the half the face lies on, #20389), keeping the
/// pieces that start at `start`: the planar faces square to
/// `plane`'s normal at that height along it. Whether the start lies in air or inside the
/// target's material does not matter, and a piece never passes the face.
///
/// # Errors
/// Always, in the stub build.
pub fn face_split_if_on_face(
    _tool: &Body,
    _target: &Body,
    _face: usize,
    _near: Vec3,
    _plane: &Plane,
    _start: f64,
    _far: f64,
) -> Result<Option<Vec<Body>>> {
    refused("face split if on face")
}

/// Whether `body` has a planar face square to `plane`'s normal at `height` along it (a prism's
/// cap there), by the body's own tolerance never over a quarter of `span`
/// (`solidcore_ops::cap::is_square_plane_at_height`).
///
/// Unanswered in the stub build (`super::unanswered`).
#[must_use]
pub fn has_cap_at(_body: &Body, _plane: &Plane, _height: f64, _span: f64) -> bool {
    unanswered("has_cap_at", false)
}

/// Whether the swept body's end cap lies on `plane` and faces its `positive` side.
///
/// Unanswered in the stub build (`super::unanswered`).
#[must_use]
pub fn has_sweep_end_cap_at(_body: &Body, _plane: &Plane, _positive: bool) -> bool {
    unanswered("has_sweep_end_cap_at", false)
}

/// The largest length or distance a build takes, and where a primitive starts its circles:
/// kernel-api's in every build.
pub use solidcraft_kernel_api::op_values::{BUILD_PARAMETER_LIMIT, SEAM_ANGLE};

/// Where a thread on `cyl`, the cylinder `b` has at `p`, starts on the frame it was built on.
///
/// Unanswered in the stub build (`super::unanswered`), so the thread keeps the world's start.
#[must_use]
pub fn cylinder_start_at(_b: &Body, _p: Vec3, _cyl: &crate::CylinderFace, _seam: impl Fn(usize) -> Option<f64>) -> Option<crate::CylinderStart> {
    unanswered("cylinder_start_at", None)
}

/// The rounds resting on an edge that a move of the faces at `_at` leaves behind: none, as this
/// build moves no face.
///
/// # Errors
/// Never.
pub fn rounds_left_on_edges(_b: &Body, _at: &[Vec3], _motion: Option<(Vec3, Vec3, Vec3, f64)>) -> Result<Vec<(usize, Option<usize>)>> {
    Ok(Vec::new())
}

/// How many faces of `b` its record holds by their definition as a sweep: none, as the solidcore
/// build answers for every body another kernel holds.
#[must_use]
pub fn sweep_face_count(_b: &Body) -> usize {
    0
}

/// The axes of the rounds Offset Face extended beside the faces it moved to make `b`: none known
/// of a body another kernel holds.
#[must_use]
pub fn extended_rounds(_b: &Body) -> &[([f64; 3], [f64; 3])] {
    &[]
}

/// What a terminal face is, under the solidcore build's name (#32651).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalKind {
    /// Every boundary edge convex: the end of something that stands out.
    Tip,
    /// Every boundary edge concave: the floor of something cut in.
    Floor,
}

/// A terminal face of a body, under the solidcore build's name (#32651).
#[derive(Clone, Debug, PartialEq)]
pub struct Terminal {
    /// The face, by its index in the body's record.
    pub face: usize,
    /// Tip or floor.
    pub kind: TerminalKind,
    /// The centroid of the face's area: its centre.
    pub centroid: [f64; 3],
    /// A point inside the face.
    pub point: [f64; 3],
    /// The face's outward unit normal at `point`.
    pub normal: [f64; 3],
    /// The face's area, mm².
    pub area: f64,
}

/// The terminal faces of `b` no larger than `max_area` (mm²).
///
/// Unanswered in the stub build (`super::unanswered`): no faces.
///
/// # Errors
/// None in the stub build.
pub fn terminals(_b: &Body, _max_area: f64) -> Result<Vec<Terminal>> {
    unanswered("terminals", Ok(Vec::new()))
}

/// Revolve to a plane: how far a profile revolves before the plane stops it, under the solidcore
/// build's names.
pub mod revolve_plane {
    pub use solidcraft_kernel_api::op_values::{Extremum, Fallback, SweepToPlane};
    use solidcraft_kernel_api::record::{Plane, Region2, Vec2, Vec3};

    use super::unanswered;

    /// Where the outer loop of `region` on `sketch`, revolved about the axis through
    /// `axis_origin` along `axis_dir`, first meets the plane through `target_origin` with unit
    /// normal `target_normal`.
    ///
    /// Unanswered in the stub build (`super::unanswered`): [`SweepToPlane::Invalid`], which a
    /// caller refuses before it revolves anything.
    #[must_use]
    pub fn sweep_to_plane(
        _sketch: &Plane,
        _axis_origin: Vec2,
        _axis_dir: Vec2,
        _region: &Region2,
        _target_origin: Vec3,
        _target_normal: Vec3,
    ) -> SweepToPlane {
        unanswered("revolve_plane::sweep_to_plane", SweepToPlane::Invalid)
    }
}

/// `tool`, a prism run along `travel`, cut at the surface of face `face` of `sheet` where it
/// crosses that surface the way it does at `near` (a point of the face): the pieces, as
/// `split_body` gives them. A cylinder, extended, meets a line along the travel twice, once on
/// each half of it either side of its axis, and only the half the face's pick lies on ends the
/// tool there (#20389): the tool is cut by that half, its long edges carried on tangentially
/// along the travel (back the way it came where the tool leaves the cylinder at the pick, on
/// ahead where it goes in), a smooth sheet a line along the travel crosses once at most; the
/// sheet reaches past the tool every way. Every other surface (and a travel along the axis, or a
/// pick on the cylinder's edge as seen along the travel) splits at the face's surface extended,
/// as `split_body` does.
///
/// # Errors
/// Always, in the stub build.
pub fn split_at_facing_side(_tool: &Body, _sheet: &Body, _face: usize, _near: Vec3, _travel: Vec3) -> Result<Vec<Body>> {
    refused("split at facing side")
}

/// Replace a complete planar face by a matched open skin.
/// Returns `None` unless positive-weight control hulls prove that the skin lies
/// on the opposite side of a separating plane (union), or inside every half-space of a convex polyhedron (cut).
/// The sewn result must be one valid closed shell. History is over `[base, skin]`.
/// This deliberately does not qualify intersecting or unsupported surfaces.
///
/// # Errors
/// Always, in the stub build.
pub fn replace_matched_face(_base: &Body, _face: usize, _skin: &Body, _cut: bool, _tolerance: f64) -> Result<Option<Body>> {
    refused("replace matched face")
}

/// Two surface bodies trimmed by each other: `a` cut where `b`'s surface (extended) meets it,
/// keeping what `keep_a` says, and `b` by `a`'s, keeping `keep_b`. A surface that stops short of
/// the other is extended to meet it when `extend` is set (naturally, its nearest boundary edge
/// up to the other's surface), else that is an error; one that ends on the other is kept whole.
/// Each body must be one face (its surface is the other's tool). The results' histories are over
/// `[a]` and `[b]`.
///
/// # Errors
/// Always, in the stub build.
pub fn mutual_trim(_a: &Body, _b: &Body, _keep_a: TrimKeep, _keep_b: TrimKeep, _extend: bool) -> Result<(Body, Body)> {
    refused("mutual trim")
}

/// Result of [`mutual_trim_extending_first`].
pub type SecondTrim = solidcraft_kernel_api::op_values::SecondTrim<Body>;

/// As [`mutual_trim_noted`], except `b` is extended only within `max_second_gap`.
///
/// # Errors
/// Always, in the stub build.
pub fn mutual_trim_extending_first(
    _a: &Body,
    _b: &Body,
    _keep_a: TrimKeep,
    _keep_b: TrimKeep,
    _extend_a: bool,
    _max_second_gap: f64,
    _sides: ShortSides,
) -> Result<SecondTrim> {
    refused("mutual trim")
}

/// [`mutual_trim`] with a surface that stops short extended at `sides`, and what came of its
/// further sides.
///
/// # Errors
/// Always, in the stub build.
pub fn mutual_trim_noted(
    _a: &Body,
    _b: &Body,
    _keep_a: TrimKeep,
    _keep_b: TrimKeep,
    _extend: bool,
    _sides: ShortSides,
) -> Result<(Body, Body, Vec<FurtherSide>)> {
    refused("mutual trim")
}

/// One step of a trim of several surfaces.
///
/// # Errors
/// Always, in the stub build.
pub fn mutual_trim_part(
    _part: &Body,
    _sheet: &Body,
    _tool: &Body,
    _keep: TrimKeep,
    _keep_tool: TrimKeep,
    _extend: bool,
    _sides: ShortSides,
) -> Result<(Body, bool, Vec<FurtherSide>)> {
    refused("mutual trim")
}

/// Two surfaces, the one that stops short of the other extended to meet it.
///
/// # Errors
/// Always, in the stub build.
pub fn extended_to_meet(
    _a: &Body,
    _b: &Body,
    _keep_a: TrimKeep,
    _keep_b: TrimKeep,
    _sides: ShortSides,
) -> Result<([Option<Body>; 2], Vec<FurtherSide>)> {
    refused("mutual trim")
}

/// The further ends of a surface that would come down on another.
///
/// # Errors
/// Always, in the stub build.
pub fn further_ends(_sheet: &Body, _drawn: &Body, _other: &Body) -> Result<Vec<Body>> {
    refused("mutual trim")
}

/// What the cuts kept of two surfaces, extended at the ends short of each other.
///
/// # Errors
/// Always, in the stub build.
pub fn kept_ends_to_meet(_a: [&Body; 3], _b: [&Body; 3]) -> Result<([Option<(Body, bool)>; 2], Vec<FurtherSide>)> {
    refused("mutual trim")
}

/// Why Split Body by a face leaves the body whole where the face's surface can't be continued:
/// never asked in the stub build.
///
/// # Errors
/// None: `None` in the stub build.
pub fn split_body_not_continued(_body: &Body, _sheet: &Body, _face: usize) -> Result<Option<String>> {
    Ok(None)
}

/// Where a plane crosses a place at which a body touches itself: never asked in the stub build.
///
/// # Errors
/// None: `None` in the stub build.
pub fn touch_on_plane(_body: &Body, _plane: &Plane) -> Result<Option<Vec3>> {
    Ok(None)
}

/// A surface body split by the complete bounded surface body `sheet` into its connected regions,
/// each region its own body: the faces are cut where the sheet's faces meet them, as they are
/// and never extended, as `trim_sheet_keep` cuts them. Every region is kept, so together the
/// parts are the whole of `body`. `None` when the sheet separates no region of `body` (it
/// misses it, only touches it, or ends inside a face): one of several tools may cross only some
/// of the pieces the others leave. Each part's history is over `[body]`, each face the face of
/// `body` it is a piece of. `body` may be closed: a closed sheet (a full turn of a surface, which
/// `Body::is_surface` cannot tell from a solid) splits into open regions the same way, so the
/// caller decides that `body` is a surface.
///
/// # Errors
/// Always, in the stub build.
pub fn split_sheet_where_it_cuts(_body: &Body, _sheet: &Body) -> Result<Option<Vec<Body>>> {
    refused("split sheet where it cuts")
}

/// The walls of a surface extrude (`walls`, swept along `along`) cut where they first run into
/// `bodies`, as solidcore-ops does it (`solidcore_ops::stop::stop_at_bodies`): each body's
/// faces exactly as they are, bounded where they end and never extended, imprinted on the walls
/// in turn. The pieces kept are those joined to the walls' start, without crossing an edge a
/// body cut: `starts` are corners of the walls at their start, one on each chain. Mesh bodies
/// and bodies apart from the walls cut nothing.
///
/// # Errors
/// Always, in the stub build.
pub fn stop_at_bodies(_walls: &Body, _bodies: &[&Body], _starts: &[Vec3], _along: Vec3) -> Result<(Body, bool)> {
    refused("stop at bodies")
}

/// A surface body trimmed along sketch curves (chains of segments in `plane`) dropped square
/// onto it: each point of a curve goes to its foot on a face's surface (the nearest point of
/// that surface, along its normal there), wherever the sketch lies, and each chain cuts the
/// faces it bounds a region on (solidcore's `trim::trim_by_dropped_curves`); a chain that bounds
/// no region on any face is refused, never left out. Dropped
/// curves have no one side, so every point of `keep` picks the region of the face nearest it,
/// as it does for a tool of several sketch curves. Each kept face is the face it is a piece of
/// (the result's history is over `[body]`).
///
/// # Errors
/// Always, in the stub build.
pub fn trim_dropped_keep(_body: &Body, _plane: &Plane, _curves: &[Vec<Seg2>], _keep: TrimKeep) -> Result<Body> {
    refused("trim dropped keep")
}

/// Trim by the complete bounded cutting sheet, keeping the connected regions picked by
/// `keep`. A multi-face sheet has no single global side: `Side` picks its connected region,
/// as it does for a tool of several sketch curves. The result's history is over `[body]`.
///
/// # Errors
/// Always, in the stub build.
pub fn trim_sheet_keep(_body: &Body, _sheet: &Body, _keep: TrimKeep) -> Result<Body> {
    refused("trim sheet keep")
}

/// The faces at `a` and `b` of a surface body rounded between two surfaces, refused when either
/// point is nearer a round (a face the body's history says a fillet or chamfer made from an edge)
/// than to its own face, or both are on one face: the check `rounded_parts` makes, for a body
/// that is kept whole.
///
/// # Errors
/// Always, in the stub build.
pub fn check_round_picks(_body: &Body, _a: Vec3, _b: Vec3) -> Result<()> {
    refused("check round picks")
}

/// `extrude_sheet` with leaning walls: the side walls of `crate::extrude_tapered_between`'s
/// solids, without their caps. Each region stands as drawn on `plane` moved `start` along its
/// normal and is swept from there to `end` (offsets in mm), its walls leaning by `taper` as they
/// go (radians; positive grows the region, so its outer wall leans out and the walls of its holes
/// lean in), its sharp corners closed by its rule in `corners` (one a region, as each solid
/// takes its own). Every loop closes: a wall leans away from the inside of its loop, which an
/// open chain does not have. Each region's solid is built and its caps left out, so what the
/// solid refuses (a taper that closes the region before the far end, a hole that meets the outer
/// wall) is refused here for the same reason. The walls form one surface body facing out of the
/// regions; each face comes from the profile segments the solid's wall does, numbered through
/// the regions in order (each its outer loop, then its holes).
///
/// # Errors
/// Always, in the stub build.
pub fn extrude_sheet_tapered(_plane: &Plane, _regions: &[Region2], _corners: &[DraftCorner], _start: f64, _end: f64, _taper: f64) -> Result<Body> {
    refused("extrude sheet tapered")
}

/// Whether the ends of an ordered planar section meet, at the sketch chain's join tolerance.
/// This distinguishes a loop from an open chain; it does not validate the section.
///
/// Unanswered in the stub build (`super::unanswered`).
#[must_use]
pub fn loft_section_closed(_chain: &[Seg2]) -> bool {
    unanswered("loft_section_closed", false)
}

/// The flat region closed 3D sketch loops bound: their plane, the region there, which segments
/// run on from the one before as one curve, and the drawn curve each segment of each loop comes
/// from.
///
/// # Errors
/// Always, in the stub build.
pub fn flat_space_region(_outer: &PointPath, _holes: &[PointPath]) -> Result<(Plane, Region2, Vec<bool>, Vec<Vec<usize>>)> {
    refused("flat space region")
}

/// Whether a section of a loft through 3D sketch curves is closed: a planar one whose ends
/// meet at the sketch chain's join tolerance, a 3D one whose path ends where it starts.
///
/// Unanswered in the stub build (`super::unanswered`).
#[must_use]
pub fn space_loft_section_closed(_section: &SpaceLoftSection) -> bool {
    unanswered("space_loft_section_closed", false)
}

/// Whether a section's ends meet as its curves meet each other.
///
/// Unanswered in the stub build (`super::unanswered`).
#[must_use]
pub fn space_loft_section_meets(_section: &SpaceLoftSection) -> bool {
    unanswered("space_loft_section_meets", false)
}

/// Whether a planar sketch chain spans a plane of its own (solidcore's
/// `loft_section_spans_plane`): a section `loft_sheet_square_ends` can be square to.
///
/// Unanswered in the stub build (`super::unanswered`).
#[must_use]
pub fn loft_section_spans_plane(_chain: &[Seg2]) -> bool {
    unanswered("loft_section_spans_plane", false)
}

/// An uncapped loft through two closed planar sketch sections with a single G1 end. The
/// original segments are the position constraints and name the walls; `tangent_at` selects
/// section 0 or 1, `crown` shapes that end, and `faced` sets the side of the sheet as in
/// `loft_sheet_with_rails`.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_sheet_planar_g1(_sections: &[(Plane, Vec<Seg2>); 2], _tangent_at: usize, _crown: f64, _faced: bool) -> Result<Body> {
    refused("loft sheet planar g1")
}

/// The lofted sheet kept between two of its sections, each wall cut back exactly to the lines
/// of its surface they lie along.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_sheet_relimited(_body: &Body, _sections: &[SpaceLoftSection], _keep: [usize; 2]) -> Result<Body> {
    refused("loft sheet relimited")
}

/// `loft_sheet_shaped` whose ends meet the straight extrusion of their section square to its
/// plane (#20545), as a solid loft's do (`LoftShape::continuity`): `continuity[e]` `g0` passes
/// through that section, `g1` leaves it square to its plane, `g2` also with no bend across it,
/// `g3` also with no change of that bend, all exactly (solidcore's square ends,
/// `solidcore_ops::sweep::loft_sheet_with_ends`). `crown[e]` (−0.9 to 3) scales how fast a square
/// end leaves, as the sampled blend's crown does: 0 at the speed of the straight way to the next
/// section. The sections are planar sketch chains, joined as `loft_sheet_shaped` takes them, with
/// no rails, connectors or end angles; at least one end is above `g0`.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_sheet_square_ends(
    _sections: &[(Plane, Vec<Seg2>)],
    _joins: &[Vec<bool>],
    _faced: bool,
    _continuity: [Continuity; 2],
    _crown: [f64; 2],
    _homogeneous_spacing: bool,
    _control_point_ends: bool,
    _steady: bool,
) -> Result<Body> {
    refused("loft sheet square ends")
}

/// One fitted face filling a closed path of 3D sketch curves that lies in no plane, its edges
/// the curves. It has no history: the face and its edges are new.
///
/// # Errors
/// Always, in the stub build.
pub fn patch_path(_path: &PointPath, _crown: f64) -> Result<Body> {
    refused("patch path")
}

/// [`patch_path`], with the piece of the path each edge of the face is.
///
/// # Errors
/// Always, in the stub build.
pub fn patch_path_from(_path: &PointPath, _crown: f64) -> Result<(Body, Vec<Option<usize>>)> {
    refused("patch path")
}

/// A planar surface filling a sketch region. Its history has no operands: the face is new.
///
/// # Errors
/// Always, in the stub build.
pub fn patch_region(_plane: &Plane, _region: &Region2) -> Result<Body> {
    refused("patch region")
}

/// [`patch_region`], with the segment of the region (its loop, its place there) each edge is.
///
/// # Errors
/// Always, in the stub build.
pub fn patch_region_from(_plane: &Plane, _region: &Region2) -> Result<(Body, Vec<[usize; 2]>)> {
    refused("patch region")
}

/// The faces of a surface body rounded between two surfaces along one seam or more, as surface
/// bodies: the face at `a`, then the rounds, rounds that share an edge together as one body, in
/// the order of the seam edges they were made from. Their histories are over `[body]`.
///
/// # Errors
/// Always, in the stub build.
pub fn rounded_parts(_body: &Body, _a: Vec3, _b: Vec3) -> Result<(Body, Vec<Body>)> {
    refused("rounded parts")
}

/// Whether the rounds of `rounded` land on `real_faces`.
///
/// # Errors
/// Always, in the stub build.
pub fn rounded_parts_land_on_faces(_rounded: &Body, _a: Vec3, _b: Vec3, _extended_faces: &Body, _real_faces: &Body) -> Result<bool> {
    refused("rounded parts")
}

/// Form a symmetric wall by joining two one-sided half walls. Require the join
/// to keep both offset skins whole and remove the common source skin.
///
/// # Errors
/// Always, in the stub build.
pub fn thicken_opposite_sides(_body: &Body, _thickness: f64) -> Result<(Body, History)> {
    refused("thicken opposite sides")
}

/// A sheet thickened by a thickness that changes at a constant rate from `from` to `to`.
///
/// # Errors
/// Always, in the stub build.
pub fn thicken_tapered(_body: &Body, _from: Vec3, _from_thickness: f64, _to: Vec3, _to_thickness: f64, _symmetric: bool) -> Result<Body> {
    refused("thicken with a varying thickness")
}

/// Per edge (in `Body::edges` order): is it a seam of a curved surface, between two pieces of it
/// or where one face of it meets itself (a whole turn of a cylinder, its seam used twice)?
/// `mesh` is the body's tessellation, whose edges are the record's.
///
/// Unanswered in the stub build (`super::unanswered`).
#[must_use]
pub fn seam_flags(_b: &Body, _mesh: &Mesh) -> Vec<bool> {
    unanswered("seam_flags", Vec::new())
}

/// The record edges (in `Body::edges` order, sorted, `edge` among them) that are one edge to the
/// user with `edge`: the pieces a seam of a curved surface cuts it into. A sphere cut by a slot
/// ends its seam on the slot's rim, so that rim's arc is two record edges where its mirror image
/// is one (#16122). Two edges are one through a vertex they share when both lie between the same
/// two faces (or pieces of one curved surface, split only by seams), neither is a seam
/// (`seam_flags`), every other edge at the vertex is a seam (or there is none), and one runs
/// on into the other there, their exact curves' tangents within `crate::smooth_edges::ANGLE`
/// of one line. A real corner, two tangent arcs of different radii and an authored split (a
/// line Split Face made, even across a curved face) leave a non-seam edge or a turn at the
/// vertex, so they stay apart. So do the pieces on either side of a point where the two faces
/// touch but cross along the pieces (a mitre's ellipse between two tubes, where the tubes are
/// tangent): a blend takes each side on its own. Just `edge` for a seam, an index out of range or a mesh body.
/// Reads exact geometry only (the record, or what the kernel holding the body gives), never a
/// mesh; each step scans the body's edges once.
///
/// Pairs of distinct faces `(x, y)` that meet along an unsplit seam of one curved surface.
///
/// Unanswered in the stub build (`super::unanswered`).
#[must_use]
pub fn seam_face_pairs(_b: &Body) -> Vec<(usize, usize)> {
    unanswered("seam_face_pairs", Vec::new())
}

/// Unanswered in the stub build (`super::unanswered`).
#[must_use]
pub fn whole_edge(_b: &Body, _edge: usize) -> Vec<usize> {
    unanswered("whole_edge", Vec::new())
}

/// The faces nearest `at` moved `distance` along their normals.
///
/// # Errors
/// Always, in the stub build.
pub fn offset_faces(_b: &Body, _at: &[Vec3], _distance: f64) -> Result<Body> {
    refused("offset faces")
}

/// The faces of `b` at indices `faces` moved `distance` along their normals.
///
/// # Errors
/// Always, in the stub build.
pub fn offset_faces_numbered(_b: &Body, _faces: &[usize], _distance: f64) -> Result<Option<Body>> {
    refused("offset faces")
}

/// The body hollowed to `thickness`, open at the faces nearest `open`.
///
/// # Errors
/// Always, in the stub build.
pub fn shell(_b: &Body, _open: &[Vec3], _thickness: f64) -> Result<Body> {
    refused("shell")
}

/// [`shell`], with what it made otherwise than asked.
///
/// # Errors
/// Always, in the stub build.
pub fn shell_noted(_b: &Body, _open: &[Vec3], _thickness: f64) -> Result<(Body, crate::ShellNotes)> {
    refused("shell")
}

/// The body hollowed with walls grown out of its faces, open at the faces nearest `open`.
///
/// # Errors
/// Always, in the stub build.
pub fn shell_outward(_b: &Body, _open: &[Vec3], _thickness: f64) -> Result<Option<(Body, Vec<crate::ThickWall>)>> {
    refused("shell")
}

/// The isoparametric curves of face `face` of `body` for Isocurve Analysis, `count` each way.
///
/// # Errors
/// Always, in the stub build.
pub fn iso_grid(_body: &Body, _face: usize, _count: usize, _chord: f64) -> Result<Vec<solidcraft_kernel_api::op_values::IsoLine>> {
    refused("iso grid")
}

/// Where `a` (or its faces `a_face`) meets `b` (or its faces `b_face`): the edges where they meet,
/// their points at `chord` mm.
///
/// # Errors
/// Always, in the stub build.
pub fn meeting_edges(
    _a: &Body,
    _a_face: Option<&[usize]>,
    _b: &Body,
    _b_face: Option<&[usize]>,
    _chord: f64,
) -> Result<Vec<solidcraft_kernel_api::op_values::MeetingEdge>> {
    refused("meeting edges")
}

/// One staying edge's pick and traversal direction on `body`'s old ruled edge chain (#43662).
///
/// # Errors
/// Always, in the stub build.
pub fn ruled_chain_edge_direction(
    _body: &Body,
    _old_edges: &[Vec3],
    _old_chain_side: Option<(Vec3, Vec3)>,
    _new_edges: &[Vec3],
) -> Result<Option<(Vec3, Vec3)>> {
    refused("ruled surface")
}

/// A ruled surface along the picked edges, with the interior control points of free strips' far
/// curves given, with what the caller may want to say about the strips.
///
/// # Errors
/// Always, in the stub build.
pub fn ruled_surface_noted(
    _body: &Body,
    _at: &[Vec3],
    _r: &solidcraft_kernel_api::op_values::Ruled,
    _handles: &[Option<Vec<Vec3>>],
) -> Result<(Body, Vec<crate::RuledNote>)> {
    refused("ruled surface")
}

/// How far an extension goes, over the stub's body.
pub type ExtendLimit<'a> = solidcraft_kernel_api::op_values::ExtendLimit<'a, Body>;
/// What an extension of a surface does, over the stub's body.
pub type ExtendOptions<'a> = solidcraft_kernel_api::op_values::ExtendOptions<'a, Body>;

/// The faces at `at` extended past their edges as `opts` says.
///
/// # Errors
/// Always, in the stub build.
pub fn extend_surface(_body: &Body, _at: &[Vec3], _opts: &ExtendOptions) -> Result<Body> {
    refused("extend surface")
}

/// [`extend_surface`], with what the caller may want to say about the extension.
///
/// # Errors
/// Always, in the stub build.
pub fn extend_surface_noted(_body: &Body, _at: &[Vec3], _opts: &ExtendOptions) -> Result<(Body, Vec<crate::ExtendNote>)> {
    refused("extend surface")
}

/// Where an extended surface has come away from a sheet a side of it lay on.
///
/// # Errors
/// Always, in the stub build.
pub fn side_parted(_before: &Body, _at: &[Vec3], _after: &Body, _beside: &Body) -> Result<Option<crate::SidePart>> {
    refused("measuring beside an extended surface")
}

/// Where the sheet `out`, extended from `body`, now runs through another of its own faces.
///
/// # Errors
/// Always, in the stub build.
pub fn extension_crossings(_body: &Body, _out: &Body) -> Result<Vec<Vec3>> {
    refused("extend surface")
}

/// [`extend_surface`] up to a whole body, with the target body's faces grown to meet it: the
/// extended surface and the grown target.
///
/// # Errors
/// Always, in the stub build.
pub fn extend_surface_growing_target(_body: &Body, _at: &[Vec3], _opts: &ExtendOptions) -> Result<(Body, Option<Body>)> {
    refused("extend surface growing its target")
}

/// Face `face` with its holes `holes` (and its outer trim, as `outer` says) removed.
///
/// # Errors
/// Always, in the stub build.
pub fn untrim(
    _body: &Body,
    _face: usize,
    _holes: solidcraft_kernel_api::op_values::UntrimHoles,
    _outer: impl Into<solidcraft_kernel_api::op_values::UntrimOuter>,
    _in_place: bool,
) -> Result<Body> {
    refused("untrim")
}

/// Face `face` trimmed back from its edges by `distance` along it, keeping the regions `keep` picks.
///
/// # Errors
/// Always, in the stub build.
pub fn inset_face(_body: &Body, _face: usize, _distance: f64, _keep: &[Vec3], _tolerance: f64) -> Result<Body> {
    refused("inset surface")
}

/// An offset of an edge or curves along face `face`, `distance` toward `toward`.
///
/// # Errors
/// Always, in the stub build.
pub fn offset_on_face(
    _body: &Body,
    _face: usize,
    _from: solidcraft_kernel_api::op_values::OffsetFrom<'_>,
    _distance: f64,
    _toward: Vec3,
    _tolerance: f64,
) -> Result<solidcraft_kernel_api::op_values::FaceOffset> {
    refused("offset on face")
}

/// [`offset_on_face`], to the side of curves lying on the face that `toward` gives, or to the
/// other side when `flip`.
///
/// # Errors
/// Always, in the stub build.
pub fn offset_on_face_to(
    _body: &Body,
    _face: usize,
    _from: solidcraft_kernel_api::op_values::OffsetFrom<'_>,
    _distance: f64,
    _toward: impl Into<solidcraft_kernel_api::op_values::OffsetToward>,
    _tolerance: f64,
    _flip: bool,
) -> Result<solidcraft_kernel_api::op_values::FaceOffset> {
    refused("offset on face")
}

/// Where a loft end's arrows point: unanswered in the stub build.
#[must_use]
pub fn loft_end_arrows(_given: &solidcraft_kernel_api::op_values::LoftArrowsGiven) -> Option<(Vec3, Option<Vec3>)> {
    unanswered("loft_end_arrows", None)
}

/// The end frames of the loft `loft_with_rails_shaped` builds through `sections` without rails
/// (`crate::loft_end_frames`): planned and skinned through the same curves, the frames turned
/// back into the order the sections are given.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_end_frames(_sections: &[(Plane, Loop2)], _joins: &[bool], _shape: &LoftShape) -> Result<[LoftEndFrame; 2]> {
    refused("loft end frames")
}

/// `loft_regions_joined` with its shape control (#16528), as `loft_with_rails_shaped` takes
/// it: connectors on sections with holes are refused.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_regions_shaped(_sections: &[(Plane, Region2)], _joins: &[bool], _shape: &LoftShape) -> Result<Body> {
    refused("loft regions shaped")
}

/// `loft_with_rails_joined` with its shape control (#16528): `shape`'s connectors pair across
/// the sections, and its ends leave as it says (an end angle or strength refused with rails;
/// ends above g0 taken along rails, #7830). With one or two rails, each rail's point
/// on a section pairs with its point on the next: the rails turn the pairing of smooth sections
/// without cutting any.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_with_rails_shaped(
    _sections: &[(Plane, Loop2)],
    _joins: &[bool],
    _rails: &[Vec<Vec3>],
    _fit: RailFit,
    _shape: &LoftShape,
) -> Result<Body> {
    refused("loft with rails shaped")
}

/// The points the skin of the loft through `sections` (plane and segments, in the order given;
/// `joins[s]` its segments' joins, `rails` its guide rails, `shape` its connectors) pairs with
/// `point` on section `section`: one on every section, in the order given (solidcore's
/// `solidcore_ops::sweep::loft_paired_points`, asked in the order the loft is matched in). `None`
/// where the skin's pairing cannot be read there. `ring` as [`loft_shown`] takes it.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_paired_points(
    _sections: &[(Plane, Vec<Seg2>)],
    _joins: &[Vec<bool>],
    _rails: &[Vec<Vec3>],
    _shape: &LoftShape,
    _ring: bool,
    _section: usize,
    _point: LoftPoint,
) -> Result<Option<Vec<LoftPoint>>> {
    refused("loft paired points")
}

/// The point of a loft section (`segs` on `plane`, as given) nearest `point`: its piece, the
/// fraction of that piece's own parameter, and how far it is (solidcore's
/// `solidcore_ops::sweep::loft_section_point`). `None` for a section with no pieces.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_section_point(_plane: &Plane, _segs: &[Seg2], _point: Vec3) -> Result<Option<(LoftPoint, f64)>> {
    refused("loft section point")
}

/// The end frames of the sheet `loft_sheet_shaped` builds (`crate::loft_sheet_end_frames`):
/// matched and skinned through the same rows, the frames in the order the sections are given.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_sheet_end_frames(
    _sections: &[(Plane, Vec<Seg2>)],
    _joins: &[Vec<bool>],
    _rails: &[Vec<Vec3>],
    _fit: RailFit,
    _shape: &LoftShape,
) -> Result<[LoftEndFrame; 2]> {
    refused("loft sheet end frames")
}

/// `loft_sheet_with_rails_joined` (or, with `faced` false, `loft_sheet_with_rails_legacy_sides`)
/// with its shape control (#16528): `shape`'s connectors pair across the sections (on closed
/// sections in the matching, on open ones as boundaries of strips that pair), and its ends leave
/// as it says (refused with rails). With one or two rails on closed sections, each rail's point
/// on a section pairs with its point on the next. A plain [`LoftShape`] is the loft without it.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_sheet_shaped(
    _sections: &[(Plane, Vec<Seg2>)],
    _joins: &[Vec<bool>],
    _rails: &[Vec<Vec3>],
    _fit: RailFit,
    _faced: bool,
    _shape: &LoftShape,
) -> Result<Body> {
    refused("loft sheet shaped")
}

/// The connectors a loft through `sections` (closed or open, in the order given) shows
/// (`crate::loft_shown`). `ring`: it is a surface loft with both ends g0, which takes closed
/// sections in one plane where it has no `rails` and no end angle; they are refused here as the
/// loft itself refuses them.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_shown(
    _sections: &[(Plane, Vec<Seg2>)],
    _joins: &[Vec<bool>],
    _rails: &[Vec<Vec3>],
    _shape: &LoftShape,
    _ring: bool,
) -> Result<Vec<LoftShown>> {
    refused("loft shown")
}

/// Whether each of `rails` meets each of `sections` (`crate::loft_rails_meet`).
///
/// # Errors
/// Always, in the stub build.
pub fn loft_rails_meet(_sections: &[(Plane, Vec<Seg2>)], _rails: &[Vec<Vec3>]) -> Result<()> {
    refused("loft rails meet")
}

/// `crate::fillet` of `radius`, each edge whose round is too large for its faces tapered to
/// fit instead, with the taper each edge took (`None`: the constant round).
///
/// # Errors
/// Always, in the stub build.
pub fn fillet_tapered(_body: &Body, _edges: &[Vec3], _radius: f64) -> Result<(Body, Vec<Option<Taper>>)> {
    refused("fillet tapered")
}

/// Fillet one edge with the radius `spline` along it, its positions from the end nearest
/// `start`. One end's radius may be zero.
///
/// # Errors
/// Always, in the stub build.
pub fn fillet_variable_spline(_body: &Body, _edge_at: Vec3, _start: Vec3, _spline: &RadiusSpline) -> Result<Body> {
    refused("fillet variable spline")
}

/// Round a chain of edges with the rolling ball whose contact with one face follows `hold`.
///
/// # Errors
/// Always, in the stub build.
pub fn fillet_hold_line(_body: &Body, _edges: &[Vec3], _hold: &[Vec3], _first: usize, _at: Vec3) -> Result<Body> {
    refused("fillet hold line")
}

/// Fillet a chain of edges joined end to end with one radius `spline` along the whole chain from
/// its end nearest `start`.
///
/// # Errors
/// Always, in the stub build.
pub fn fillet_variable_spline_chain(_body: &Body, _edges: &[Vec3], _start: Vec3, _spline: &RadiusSpline) -> Result<Body> {
    refused("fillet variable spline chain")
}

/// Fillet several chains of edges in one blend, each of `chains` with the radius `spline` along the
/// whole of it from its end nearest `start`.
///
/// # Errors
/// Always, in the stub build.
pub fn fillet_variable_spline_chains(_body: &Body, _chains: &[Vec<Vec3>], _start: Vec3, _spline: &RadiusSpline) -> Result<Body> {
    refused("fillet variable spline chains")
}

/// A two-sided patch: one face that meets boundary `i` at the continuity its `order` asks for (G0 up
/// to G3), with `samples` stations every boundary must carry and `crown` shaping the middle of the
/// patch without touching any boundary condition (0 the plain blend, up to 3 fuller, down to -0.9
/// flatter). Three or four boundaries are refused.
///
/// # Errors
/// Always, in the stub build.
pub fn boundary_patch(_boundaries: &[Boundary], _crown: f64, _samples: usize) -> Result<Body> {
    refused("boundary patch")
}

/// The one-face sheet of a planar loop raised to a smooth dome, `crown` times the loop's size high
/// along the loop plane's normal, the sheet's edges kept and the plane kept along them to the
/// highest of `orders`.
///
/// # Errors
/// Always, in the stub build.
pub fn crown_loop_sheet(_sheet: &Body, _crown: f64, _orders: &[Continuity]) -> Result<Body> {
    refused("crown loop sheet")
}

/// A blend surface through `sections`, in order, that leaves the first and the last of them with
/// the continuity their frames ask for.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_blend(_sections: &[Vec<Frame>], _orders: [Continuity; 2], _crown: [f64; 2], _samples: usize) -> Result<Body> {
    refused("loft blend")
}

/// A sheet of one face through closed sections, in order, and whether one of them has a corner.
///
/// # Errors
/// Always, in the stub build.
pub fn closed_loft(_sections: &[ClosedLoftSection<'_, Body>], _orders: [Continuity; 2], _crown: [f64; 2], _samples: usize) -> Result<(Body, bool)> {
    refused("closed loft")
}

/// `loft_blend` in strips side by side along the sections, sewn into one surface.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_blend_strips(_strips: &[Vec<Vec<Frame>>], _orders: [Continuity; 2], _crown: [f64; 2], _samples: usize) -> Result<Body> {
    refused("loft blend strips")
}

/// `sweep_with` with each run of lines that carry on one another in a straight line one wall,
/// and each run of free-form segments that `one_curve` says are pieces of one curve (the spans of
/// one spline or ellipse) swept as that curve into one wall, as `extrude_whole_sides` makes an
/// extrusion's sides. A profile placed at stations (a twist, an end scale, rails, a direction) is
/// swept as `sweep_with` sweeps it.
///
/// # Errors
/// Always, in the stub build.
pub fn sweep_whole_sides(
    _plane: &Plane,
    _region: &Region2,
    _path: &[PathSeg],
    _ctl: &SweepOptions,
    _one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Body> {
    refused("sweep whole sides")
}

/// `sweep` with sweep options. The default options are exactly `sweep`; a twist, an end
/// scale, guide rails or an orientation direction place the profile at stations along the path.
///
/// # Errors
/// Always, in the stub build.
pub fn sweep_with(_plane: &Plane, _region: &Region2, _path: &[PathSeg], _ctl: &SweepOptions) -> Result<Body> {
    refused("sweep with")
}

/// `sweep_sheet_points` with sweep options.
///
/// # Errors
/// Always, in the stub build.
pub fn sweep_sheet_points_with(_plane: &Plane, _chains: &[Vec<Seg2>], _path: &[Vec3], _ctl: &SweepOptions) -> Result<Body> {
    refused("sweep sheet points with")
}

/// The orientation of a sweep along `path` that keeps its profile at a fixed angle to the faces
/// `faces` of `body`, on which the path has to lie.
///
/// # Errors
/// Always, in the stub build.
pub fn sweep_over_faces(_body: &Body, _faces: &[usize], _path: &[PathSeg], _twist: f64) -> Result<SweepOrientation> {
    refused("sweep over faces")
}

/// `sweep_over_faces` along a path through 3D sketch curves.
///
/// # Errors
/// Always, in the stub build.
pub fn sweep_over_faces_point_path(_body: &Body, _faces: &[usize], _path: &PointPath, _twist: f64) -> Result<SweepOrientation> {
    refused("sweep over faces point path")
}

/// `sweep_sheet_with` with each run of segments that `one_curve` says are pieces of one curve
/// swept into one wall (`adapter::sweep_sheet_whole_curves`).
///
/// # Errors
/// Always, in the stub build.
pub fn sweep_sheet_whole_curves(
    _plane: &Plane,
    _chains: &[Vec<Seg2>],
    _path: &[PathSeg],
    _ctl: &SweepOptions,
    _one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Body> {
    refused("sweep sheet whole curves")
}

/// `sweep_sheet` with sweep options (`adapter::sweep_sheet_with`).
///
/// # Errors
/// Always, in the stub build.
pub fn sweep_sheet_with(_plane: &Plane, _chains: &[Vec<Seg2>], _path: &[PathSeg], _ctl: &SweepOptions) -> Result<Body> {
    refused("sweep sheet with")
}

/// Sweep a planar region along a path through 3D sketch curves: its splines exactly, its
/// polylines as lines.
///
/// # Errors
/// Always, in the stub build.
pub fn sweep_point_path_with(_plane: &Plane, _region: &Region2, _path: &PointPath, _ctl: &SweepOptions) -> Result<Body> {
    refused("sweep point path with")
}

/// `sweep_sheet_whole_curves` along a path through 3D sketch curves.
///
/// # Errors
/// Always, in the stub build.
pub fn sweep_sheet_point_path_whole_curves(
    _plane: &Plane,
    _chains: &[Vec<Seg2>],
    _path: &PointPath,
    _ctl: &SweepOptions,
    _one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Body> {
    refused("sweep sheet point path whole curves")
}

/// A surface swept from chains of sketch segments on `plane` along a path through 3D sketch
/// curves: each spline exactly, each polyline as its lines.
///
/// # Errors
/// Always, in the stub build.
pub fn sweep_sheet_point_path_with(_plane: &Plane, _chains: &[Vec<Seg2>], _path: &PointPath, _ctl: &SweepOptions) -> Result<Body> {
    refused("sweep sheet point path with")
}

/// The piece's points in its direction of travel: the polyline, or the spline's samples.
///
/// Unanswered in the stub build ([`super::unanswered`]).
#[must_use]
pub fn piece_points(_piece: &PointPiece) -> Vec<Vec3> {
    unanswered("piece_points", Vec::new())
}

/// The piece's exact segments in the direction of travel; `None` for a polyline.
///
/// # Errors
/// Always, in the stub build.
pub fn piece_spans(_piece: &PointPiece) -> Result<Option<Vec<PathSeg>>> {
    refused("piece spans")
}

/// The points of `point_path_points`, each with its piece and the fraction of it.
///
/// # Errors
/// Always, in the stub build.
pub fn point_path_outline(_path: &PointPath) -> Result<Vec<SpaceLoftPoint>> {
    refused("point path outline")
}

/// The path as one polyline: the first piece's points, then each next piece's after its first.
///
/// Unanswered in the stub build ([`super::unanswered`]).
#[must_use]
pub fn point_path_points(_path: &PointPath) -> Vec<Vec3> {
    unanswered("point_path_points", Vec::new())
}

/// [`point_path_points`] with exact interior crossings on `planes`.
///
/// Unanswered in the stub build ([`super::unanswered`]).
#[must_use]
pub fn point_path_points_at_planes(_path: &PointPath, _planes: &[(Vec3, Vec3)]) -> Vec<Vec3> {
    unanswered("point_path_points_at_planes", Vec::new())
}

/// The path as segments, each spline span exactly.
///
/// # Errors
/// Always, in the stub build.
pub fn path_segs(_path: &PointPath) -> Result<Vec<PathSeg>> {
    refused("the segments of a path")
}

/// `loft_sheet_space_with_rails` where the pieces of one drawn curve are one curve for the loft:
/// `joins[s]` says which pieces of a planar section `s` come from the sketch curve of the piece
/// before them.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_sheet_space_with_rails_joined(
    _sections: &[SpaceLoftSection],
    _joins: &[Vec<bool>],
    _rails: &[Vec<Vec3>],
    _fit: RailFit,
    _homogeneous_spacing: bool,
    _steady: bool,
) -> Result<Body> {
    refused("loft sheet space with rails joined")
}

/// `loft_sheet_space_with_rails_joined` without rails, with connectors given as points in space.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_sheet_space_connected(
    _sections: &[SpaceLoftSection],
    _joins: &[Vec<bool>],
    _connectors: &[Vec<SpaceLoftPoint>],
    _faced: bool,
    _homogeneous_spacing: bool,
    _steady: bool,
) -> Result<Body> {
    refused("loft sheet space connected")
}

/// The point at a fraction of a 3D sketch curve, as a loft connector's point on it is placed.
///
/// # Errors
/// Always, in the stub build.
pub fn space_loft_curve_point(_path: &PointPath, _fraction: f64) -> Result<Option<Vec3>> {
    refused("space loft curve point")
}

/// The connectors a surface loft through open 3D sketch sections shows, points in space.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_space_shown(
    _sections: &[SpaceLoftSection],
    _joins: &[Vec<bool>],
    _connectors: &[Vec<SpaceLoftPoint>],
    _steady: bool,
) -> Result<Vec<(Option<usize>, Vec<SpaceLoftPoint>)>> {
    refused("loft space shown")
}

/// The points a surface loft through open 3D sketch sections pairs with one on a section.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_space_paired(
    _sections: &[SpaceLoftSection],
    _joins: &[Vec<bool>],
    _connectors: &[Vec<SpaceLoftPoint>],
    _on: (usize, usize, f64),
    _steady: bool,
) -> Result<Option<Vec<SpaceLoftPoint>>> {
    refused("loft space paired")
}

/// `loft_sheet_space_with_rails_joined` as designs saved before `faced` built it.
///
/// # Errors
/// Always, in the stub build.
pub fn loft_sheet_space_with_rails_legacy_sides(
    _sections: &[SpaceLoftSection],
    _joins: &[Vec<bool>],
    _rails: &[Vec<Vec3>],
    _fit: RailFit,
    _homogeneous_spacing: bool,
    _steady: bool,
) -> Result<Body> {
    refused("loft sheet space with rails legacy sides")
}

/// A loft blend's sections read off bodies, as solidcore's adapter's `loft_blend` module names
/// them.
pub mod loft_blend {
    use solidcraft_kernel_api::op_values::Frame;
    use solidcraft_kernel_api::record::Vec3;

    use super::super::body::{Body, refused};
    use crate::Result;

    /// The frames along the chain of `edges` of `body` a loft blend leaves from, `stations` of
    /// them, leaving towards `leave`.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn section_frames(_body: &Body, _edges: &[Vec3], _leave: Vec3, _stations: usize) -> Result<Vec<Frame>> {
        refused("loft blend section frames")
    }

    /// The frames of the chain of `edges` of `body` at the stations [`section_frames`] puts on it,
    /// `stations` of them, each leaving along `leave`, for a section the blend holds by position
    /// alone.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn section_positions(_body: &Body, _edges: &[Vec3], _leave: Vec3, _stations: usize) -> Result<Vec<Frame>> {
        refused("loft blend section positions")
    }

    /// Whether the edges of `body` picked at `edges` make a chain that closes on itself.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn section_closes(_body: &Body, _edges: &[Vec3]) -> Result<bool> {
        refused("loft blend section closes")
    }

    /// The shares of an edge chain's length at which it passes from one face to the next.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn face_breaks(_body: &Body, _edges: &[Vec3]) -> Result<Vec<f64>> {
        refused("loft blend face breaks")
    }

    /// Where to cut the sections of a loft into strips: nowhere, in the stub build.
    pub fn strip_parts(_breaks: [&[f64]; 2], turned: &[bool]) -> Vec<Vec<[f64; 2]>> {
        turned.iter().map(|_| vec![[0.0, 1.0]]).collect()
    }

    /// [`section_frames`] on each of the parts of the chain.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn section_frames_in_parts(_body: &Body, _edges: &[Vec3], _leave: Vec3, _stations: usize, _parts: &[[f64; 2]]) -> Result<Vec<Vec<Frame>>> {
        refused("loft blend section frames")
    }

    /// [`section_positions`] on each of the parts of the chain.
    ///
    /// # Errors
    /// Always, in the stub build.
    pub fn section_positions_in_parts(_body: &Body, _edges: &[Vec3], _leave: Vec3, _stations: usize, _parts: &[[f64; 2]]) -> Result<Vec<Vec<Frame>>> {
        refused("loft blend section positions")
    }
}

/// What a search for the largest blend size that fits found, over the stub build's body.
pub type FitSearch = solidcraft_kernel_api::op_values::FitSearch<Body, crate::KernelError>;

/// `chamfer_max`, with what the search found when nothing builds.
///
/// # Errors
/// Always, in the stub build.
pub fn chamfer_max_why(_body: &Body, _edges: &[Vec3], _distance: f64, _hint: Option<f64>) -> Result<FitSearch> {
    refused("chamfer max why")
}

/// `fillet_max`, with what the search found when nothing builds.
///
/// # Errors
/// Always, in the stub build.
pub fn fillet_max_why(_body: &Body, _edges: &[Vec3], _radius: f64, _turn: FilletTurn, _hint: Option<f64>) -> Result<FitSearch> {
    refused("fillet max why")
}

/// Whether the chamfer of a distance a refusal named and an angle builds: none does in the stub.
pub fn chamfer_angle_builds(_body: &Body, _edges: &[Vec3], _distance: f64, _angle: f64, _first: impl Into<FirstFace>) -> bool {
    false
}

/// `chamfer_sides_max`, with what the search found when nothing builds.
///
/// # Errors
/// Always, in the stub build.
pub fn chamfer_sides_max_why(_body: &Body, _edges: &[Vec3], _d1: f64, _side: ChamferSide, _first: impl Into<FirstFace>) -> Result<FitSearch> {
    refused("chamfer sides max why")
}

/// The stretches of a run that `others` leave open together.
///
/// # Errors
/// Always, in the stub build.
pub fn open_stretches_among(
    _others: &[&Body],
    _run: [[f64; 3]; 2],
    _gap: [f64; 2],
    _air: [f64; 3],
    _tol: f64,
) -> Result<Vec<solidcraft_kernel_api::op_values::OpenStretch>> {
    refused("open stretches among")
}

/// The channel between two walls filled as `options` asks. The inner `Err` is a fill the channel
/// cannot take, with the size that builds.
///
/// # Errors
/// Always, in the stub build.
pub fn fill_channel(
    _left: &[Seg2],
    _right: &[Seg2],
    _depth_normal: Option<Vec2>,
    _options: &solidcraft_kernel_api::op_values::FillOptions,
) -> Result<std::result::Result<solidcraft_kernel_api::op_values::ChannelFill, solidcraft_kernel_api::op_values::FillRefusal>> {
    refused("channel fill")
}

/// `left` and `right` cut back to the line touching both from `up`'s side, the face `below` that
/// line. The inner `Err` is a pair refused with a reason.
///
/// # Errors
/// Always, in the stub build.
pub fn bridge_walls(
    _left: &Seg2,
    _right: &Seg2,
    _up: Vec2,
    _below: f64,
) -> Result<std::result::Result<solidcraft_kernel_api::op_values::BridgedWalls, solidcraft_kernel_api::op_values::FillRefusal>> {
    refused("bridge walls")
}

/// What each corner rule gives at every sharp corner of `region` drafted by `taper` at
/// `distance`.
///
/// # Errors
/// Always, in the stub build.
pub fn draft_corners(_region: &Region2, _distance: f64, _taper: f64) -> Result<Vec<solidcraft_kernel_api::op_values::CornerReport>> {
    refused("draft corners")
}

/// Faces `faces` of `body` faired as `opts` asks, with what the run did.
///
/// # Errors
/// Always, in the stub build.
pub fn fair_faces(
    _body: &Body,
    _faces: &[usize],
    _opts: &solidcraft_kernel_api::op_values::FairOptions,
) -> Result<(Body, solidcraft_kernel_api::op_values::FairReport)> {
    refused("fair faces")
}

/// A patch on the loop of edges at `at` whose picks may lie on several bodies, as `spec` asks, with
/// what the fill achieved.
///
/// # Errors
/// Always, in the stub build.
pub fn patch_edges_across(
    _bodies: &[&Body],
    _at: &[Vec3],
    _spec: &solidcraft_kernel_api::op_values::PatchSpec,
) -> Result<(Body, solidcraft_kernel_api::op_values::PatchReport)> {
    refused("patch edges across")
}

/// A patch on each closed loop of the edges at `at`, as `spec` asks, with what each fill achieved.
///
/// # Errors
/// Always, in the stub build.
pub fn patch_loops_across(
    _bodies: &[&Body],
    _at: &[Vec3],
    _spec: &solidcraft_kernel_api::op_values::PatchSpec,
) -> Result<Vec<(Body, solidcraft_kernel_api::op_values::PatchReport)>> {
    refused("patch loops across")
}

/// A patch on the loop of edges at `at` as `spec` asks, with what the general fill achieved.
///
/// # Errors
/// Always, in the stub build.
pub fn patch_edges_report(
    _body: &Body,
    _at: &[Vec3],
    _spec: &solidcraft_kernel_api::op_values::PatchSpec,
) -> Result<(Body, solidcraft_kernel_api::op_values::PatchReport)> {
    refused("patch edges report")
}

/// Where a curve of a boundary surface comes from, over the stub build's body.
pub type CurveSource<'a> = solidcraft_kernel_api::op_values::CurveSource<'a, Body>;

/// A curve of a boundary surface, over the stub build's body.
pub type BoundaryCurve<'a> = solidcraft_kernel_api::op_values::BoundaryCurve<'a, Body>;

/// A surface through the curves `u` one way and `v` the other.
///
/// # Errors
/// Always, in the stub build.
pub fn boundary_surface(_u: &[BoundaryCurve], _v: &[BoundaryCurve]) -> Result<Body> {
    refused("boundary surface")
}

/// How a boundary surface meets the faces beside `curve`'s edges.
///
/// # Errors
/// Always, in the stub build.
pub fn boundary_side_seams(
    _made: &Body,
    _curve: &BoundaryCurve,
    _samples: usize,
    _tolerances: crate::ContinuityTolerances,
) -> Result<Option<crate::ContinuityReport>> {
    refused("continuity")
}

/// [`boundary_surface`], with what the caller may want to say about it.
///
/// # Errors
/// Always, in the stub build.
pub fn boundary_surface_noted(_u: &[BoundaryCurve], _v: &[BoundaryCurve]) -> Result<(Body, Vec<crate::BoundaryNote>)> {
    refused("boundary surface")
}

/// Per record edge, which of its ends run on into another piece of one edge, as the solidcore
/// build's `RunningOn`: none known, in the stub build, which reads no geometry. It is never
/// complete, so a caller keeps none of it and asks again.
#[derive(Clone, Debug, Default)]
pub struct RunningOn;

impl RunningOn {
    /// Body `b`'s: none known. Unanswered in the stub build ([`super::unanswered`]).
    #[must_use]
    pub fn of(_b: &Body) -> Self {
        unanswered("RunningOn::of", RunningOn)
    }

    /// The pieces of the one edge `edge` is part of: `edge` alone, as no piece is known to run
    /// on into another.
    #[must_use]
    pub fn whole_edge(&self, edge: usize) -> Vec<usize> {
        vec![edge]
    }

    /// Whether every item it was worked out from was read: never, in the stub build.
    #[must_use]
    pub fn complete(&self) -> bool {
        false
    }

    /// Does edge `edge` run on into another piece at end `end`? No, in the stub build.
    #[must_use]
    pub fn at(&self, _edge: usize, _end: usize) -> bool {
        false
    }
}

/// `body` repaired as `opts` asks, with what was done.
///
/// # Errors
/// Always, in the stub build.
pub fn repair(
    _body: &Body,
    _opts: &solidcraft_kernel_api::op_values::RepairOptions,
) -> Result<(Body, solidcraft_kernel_api::op_values::RepairReport)> {
    refused("repair")
}

/// The faces `faces` sewn into a closed solid.
///
/// # Errors
/// Always, in the stub build.
pub fn sew(_faces: &[solidcraft_kernel_api::op_values::FaceSpec]) -> Result<Body> {
    refused("sew")
}

/// The faces `faces` sewn into a closed solid that may touch itself.
///
/// # Errors
/// Always, in the stub build.
pub fn sew_touching(_faces: &[solidcraft_kernel_api::op_values::FaceSpec]) -> Result<Body> {
    refused("sew touching")
}

/// [`sew_touching`], with the face of `faces` each face of the body was sewn from.
///
/// # Errors
/// Always, in the stub build.
pub fn sew_touching_traced(_faces: &[solidcraft_kernel_api::op_values::FaceSpec]) -> Result<(Body, Option<Vec<usize>>)> {
    refused("sew touching")
}

/// A Delete Face that may delete more than the pick, over the stub build's body.
pub type Grown = solidcraft_kernel_api::op_values::Grown<Body>;

/// [`delete_faces`], and where it refuses, the pick grown by the first rule whose larger
/// selection heals.
///
/// # Errors
/// Always, in the stub build.
pub fn delete_faces_grown(_body: &Body, _faces: &[usize]) -> Result<Grown> {
    refused("delete faces grown")
}

/// The solid that the faces `faces` of `body` stand for.
///
/// # Errors
/// Always, in the stub build.
pub fn face_set_tool(_body: &Body, _faces: &[usize]) -> std::result::Result<crate::FaceSetTool, crate::FaceSetRefusal> {
    Ok(refused("face set tool")?)
}

/// The uniform prism `body` is along `plane`'s normal, when its record proves it one.
///
/// # Errors
/// Always, in the stub build.
pub fn certified_prism_section(_body: &Body, _plane: &Plane) -> Result<Option<solidcraft_kernel_api::op_values::PrismSection>> {
    refused("certified prism section")
}

/// The edges of `body` picked by the points `at` on them, chained, each with whether the chain
/// runs along it.
///
/// # Errors
/// Always, in the stub build.
pub fn chain(_body: &Body, _at: &[Vec3]) -> Result<Vec<(usize, bool)>> {
    refused("chain")
}

/// Whether `chain` of `body`'s edges closes on itself.
///
/// Unanswered in the stub build ([`super::unanswered`]).
#[must_use]
pub fn chain_closes(_body: &Body, _chain: &[(usize, bool)]) -> bool {
    unanswered("chain_closes", false)
}

/// The body of `solid`, a closed solid given as its faces.
///
/// # Errors
/// Always, in the stub build.
pub fn solid_from_faces(_solid: &solidcraft_kernel_api::faces::Solid) -> Result<Body> {
    refused("solid from faces")
}

/// `bodies` sewn into one within `tolerance`, their edges first split at the operands' vertices.
///
/// # Errors
/// Always, in the stub build.
pub fn stitch_split(_bodies: &[&Body], _tolerance: f64) -> Result<Body> {
    refused("split and stitch")
}

/// For each of the guide `points`, whether it comes within `tolerance` of the trimmed material of
/// `body`.
///
/// # Errors
/// Always, in the stub build.
pub fn trimmed_guides(_body: &Body, _points: &[Vec3], _tolerance: f64) -> Result<Vec<bool>> {
    refused("trimmed guides")
}

/// Whether face `face` of `body` is a spline face trimmed to the rectangle `span` of its
/// parameters.
///
/// # Errors
/// Always, in the stub build.
pub fn has_rectangular_trim(_body: &Body, _face: usize, _span: [[f64; 2]; 2]) -> Result<bool> {
    refused("rectangular trim")
}

/// The plane the edges `edges` of `body` lie in, when they lie in one.
///
/// # Errors
/// Always, in the stub build.
pub fn edge_wire_plane(_body: &Body, _edges: &[usize]) -> Result<Option<Plane>> {
    refused("edge wire plane")
}

/// `target` morphed by mapping `base`'s face `base_face` onto `control`'s face `control_face`.
///
/// # Errors
/// Always, in the stub build.
pub fn morph_surface(
    _target: &Body,
    _base: &Body,
    _base_face: usize,
    _control: &Body,
    _control_face: usize,
    _options: &solidcraft_kernel_api::op_values::MorphOptions,
) -> Result<Body> {
    refused("morph")
}

/// The chosen faces and every face on the same surface joined to them (the halves of a hole's
/// wall), as face indices.
///
/// Unanswered in the stub build (`super::unanswered`): the chosen faces alone, as for a mesh body,
/// since which faces share a surface is the kernel's reading of their forms.
#[must_use]
pub fn with_same_surface(_b: &Body, chosen: &[usize]) -> Vec<usize> {
    unanswered("with_same_surface", chosen.to_vec())
}

/// Whether two non-analytic face records lie on one surface within `tol`.
///
/// Unanswered in the stub build (`super::unanswered`): `false`, as for two faces of different
/// kinds, since comparing their spline nets is the kernel's.
#[must_use]
pub fn same_face_record_surface(_a: &solidcraft_kernel_api::record::brep::Face, _b: &solidcraft_kernel_api::record::brep::Face, _tol: f64) -> bool {
    unanswered("same_face_record_surface", false)
}

/// The direction faces `faces` (each a body and a record face index of it) all run straight
/// along within the zone tolerance, proved.
///
/// # Errors
/// Always, in the stub build.
pub fn straight_direction(_faces: &[(&Body, usize)]) -> Result<solidcraft_kernel_api::op_values::Straight> {
    refused("straight direction")
}

/// The outer trim's parameter box of face `face`: `[[u0, u1], [v0, v1]]` on its surface.
///
/// # Errors
/// Always, in the stub build.
pub fn face_parameter_span(_body: &Body, _face: usize) -> Result<[[f64; 2]; 2]> {
    refused("face parameter span")
}

/// The boundary loops of face `face`, each edge with the one other face it bounds.
///
/// # Errors
/// Always, in the stub build.
pub fn face_boundaries(_body: &Body, _face: usize) -> Result<Vec<Vec<crate::BoundaryEdge>>> {
    refused("face boundaries")
}

/// A tensor spline surface as an open sheet on a fitted chart, and the distance sampled between
/// them. The solidcore build takes solidcraft-geom's `NurbsSurface`; the stub reads no surface, so
/// it takes any, and the router names no spline crate.
///
/// # Errors
/// Always, in the stub build.
pub fn fitted_nurbs_sheet<S: ?Sized>(_surface: &S, _tolerance: f64) -> Result<(Body, f64)> {
    refused("fitted nurbs sheet")
}

/// [`fitted_nurbs_sheet`] for the region of the surface inside closed straight wires in its
/// parameter plane.
///
/// # Errors
/// Always, in the stub build.
pub fn fitted_nurbs_region_sheet<S: ?Sized>(_surface: &S, _boundaries: &[Vec<[f64; 2]>], _tolerance: f64) -> Result<(Body, f64)> {
    refused("fitted nurbs region sheet")
}

/// A tensor spline surface as an open sheet on its own chart. The solidcore build takes
/// solidcraft-geom's `NurbsSurface`; the stub reads no surface, so it takes any.
///
/// # Errors
/// Always, in the stub build.
pub fn nurbs_sheet<S: ?Sized>(_surface: &S) -> Result<Body> {
    refused("nurbs sheet")
}

/// [`nurbs_sheet`] for the region of the surface inside closed straight wires in its parameter
/// plane.
///
/// # Errors
/// Always, in the stub build.
pub fn nurbs_region_sheet<S: ?Sized>(_surface: &S, _boundaries: &[Vec<[f64; 2]>]) -> Result<Body> {
    refused("nurbs region sheet")
}

/// One trimmed face of a tensor spline surface inside closed straight wires in its parameter
/// plane, on a plane where its control hull is planar.
///
/// # Errors
/// Always, in the stub build.
pub fn nurbs_region_sheet_with_planar_support<S: ?Sized>(_surface: &S, _boundaries: &[Vec<[f64; 2]>]) -> Result<Body> {
    refused("nurbs region sheet with planar support")
}

/// What an extrude To Next found ([`extrude_to_next`]), over the stub's body.
pub type ToNextEnd = solidcraft_kernel_api::op_values::ToNextEnd<Body>;

/// A solid extrude To Next: the straight prism `prism`, run along `along` past every body, cut
/// where each part of it first meets the material of `bodies`.
///
/// # Errors
/// Always, in the stub build.
pub fn extrude_to_next(_prism: &Body, _bodies: &[&Body], _along: Vec3) -> Result<ToNextEnd> {
    refused("the extrude To Next")
}

/// [`extrude_to_next`] for the tool of a cut.
///
/// # Errors
/// Always, in the stub build.
pub fn cut_to_next(_prism: &Body, _bodies: &[&Body], _along: Vec3) -> Result<ToNextEnd> {
    refused("the extrude To Next")
}

/// A straight wall run To Next: the solid `wall` describes, its long sides leaning by `draft`, cut where each part of it first meets the material of `bodies`.
///
/// # Errors
/// Always, in the stub build.
pub fn wall_to_next(
    _wall: &cad_geom::plane_geom::DirectedWall,
    _travel: f64,
    _thickness: f64,
    _draft: Option<(Vec3, f64)>,
    _bodies: &[&Body],
) -> Result<(Body, Vec<cad_geom::plane_geom::WallFace>, ToNextEnd)> {
    refused("the wall To Next")
}

/// A chamfer of a turned part's end: the revolved section cut from the body.
///
/// # Errors
/// Always, in the stub build.
pub fn chamfer_end(_body: &Body, _end: &solidcraft_kernel_api::EndChamfer) -> Result<Body> {
    refused("an end chamfer")
}

/// The edges a blend picks at `pts`, in groups whose rounds may meet; `None` (counted) in the
/// stub build, as for a body that is not a B-rep.
#[must_use]
pub fn blend_edge_groups(_body: &Body, _pts: &[Vec3]) -> Option<Vec<Vec<usize>>> {
    unanswered("blend_edge_groups", None)
}

/// A point on each half of `plane` either side of the axis through `origin` along `axis`: where
/// a revolve To the plane can end.
///
/// # Errors
/// Always, in the stub build.
pub fn half_planes_about(_origin: Vec3, _axis: Vec3, _plane: &Plane) -> Result<[Vec3; 2]> {
    refused("the half planes about an axis")
}

/// A sewn body with the faces that run on past a seam's ends set apart, as the solidcore build
/// names it; the stub build makes none.
#[derive(Clone, Debug)]
pub struct SeamEndsSetApart {
    /// The pieces along the seams.
    pub kept: Body,
}

/// A sewn body's faces that run on past a seam's ends split there and set apart.
///
/// # Errors
/// Always, in the stub build.
pub fn seam_ends_set_apart(_sewn: &Body) -> Result<Option<SeamEndsSetApart>> {
    refused("setting a seam's ends apart")
}

/// What [`seam_ends_set_apart`] kept, blended, sewn back to the pieces set aside.
///
/// # Errors
/// Always, in the stub build.
pub fn seam_ends_rejoined(_apart: &SeamEndsSetApart, _blended: &Body) -> Result<Body> {
    refused("rejoining a seam's ends")
}

/// Whether two surface bodies sewn into `sewn` were sewn along whole edges.
///
/// # Errors
/// Always, in the stub build.
pub fn sewn_along_whole_edges(_sewn: &Body) -> Result<bool> {
    refused("whether a seam is sewn along whole edges")
}

/// The faces of `solid` a seam with `sheet` runs across, from the face at `at`, as one surface body.
///
/// # Errors
/// Always, in the stub build.
pub fn faces_crossed_from(
    _solid: &Body,
    _sheet: &Body,
    _at: Vec3,
    _kept: Vec3,
    _extend: bool,
    _sides: ShortSides,
) -> Result<Option<(Body, Option<FurtherSide>)>> {
    refused("the faces a seam crosses")
}

/// The first edge of `sewn` where one of the bodies sewn meets another along an edge that already
/// joins two faces.
///
/// # Errors
/// Always, in the stub build.
pub fn sewn_beside_shared_edge(_sewn: &Body, _tol: f64) -> Result<Option<usize>> {
    refused("an edge beside a shared one")
}

/// The distance a stitch asked for `tol` pairs edges at: `tol` itself, as the stub build sews none.
#[must_use]
pub fn stitch_distance(_bodies: &[&Body], tol: f64) -> f64 {
    tol
}

/// The seams two surface bodies were sewn along in `sewn`, each as its edges.
///
/// # Errors
/// Always, in the stub build.
pub fn sewn_seams(_sewn: &Body) -> Result<Vec<Vec<usize>>> {
    refused("sewn seams")
}

/// The first of `seams` whose chamfer's first distance would change sides between the two sewn
/// bodies, by its index; `None` when each keeps one.
///
/// # Errors
/// Always, in the stub build.
pub fn sewn_seam_changing_chamfer_side(_sewn: &Body, _seams: &[Vec<Vec3>], _first: impl Into<FirstFace>) -> Result<Option<usize>> {
    refused("chamfer sides")
}

/// Loft edge section.
///
/// # Errors
/// Returns the kernel refusal for unsupported inputs or an unavailable backend.
pub fn loft_edge_section(_body: &Body, _picks: &[Vec3]) -> Result<SpaceLoftSection> {
    refused("loft edge section")
}

/// Loft sheet merge tangent.
///
/// # Errors
/// Returns the kernel refusal for unsupported inputs or an unavailable backend.
pub fn loft_sheet_merge_tangent(_sections: &[(Plane, Vec<Seg2>)], _joins: &[Vec<bool>], _faced: bool, _shape: &LoftShape) -> Result<Body> {
    refused("loft sheet merge tangent")
}

/// Adapt boundary guide.
///
/// # Errors
/// Returns the kernel refusal for unsupported inputs or an unavailable backend.
pub fn adapt_boundary_guide(_path: &PointPath, _sections: &[BoundaryCurve]) -> Result<PointPath> {
    refused("adapt boundary guide")
}

/// Align boundary guide.
///
/// # Errors
/// Returns the kernel refusal for unsupported inputs or an unavailable backend.
pub fn align_boundary_guide(_path: &PointPath, _sections: &[BoundaryCurve], _selected: [bool; 2]) -> Result<PointPath> {
    refused("align boundary guide")
}

/// `f` as it is: the stub refuses every round before any size is named.
pub fn with_searched_sizes<T>(f: impl FnOnce() -> T) -> T {
    f()
}

/// `f` as it is: the stub refuses every blend.
pub fn with_voids_kept<T>(f: impl FnOnce() -> T) -> T {
    f()
}
