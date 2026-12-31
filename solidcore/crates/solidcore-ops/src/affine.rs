//! Affine maps from an application's numbers, as the matrices [`crate::Body::transform`] and
//! [`crate::curve::transform`] take: rows 0-2 the images of x, y and z, row 3 the translation
//! (`p' = p·A + t`), the fourth column `(0, 0, 0, 1)`. A move, a turn about a line, a scale
//! about a point, a mirror in a plane, one map after another, and the map that undoes one. The maps are the kernel's
//! ([`solidcore::Transform::translation`], [`solidcore::Transform::rotation`],
//! [`solidcore::Transform::uniform_scaling`], [`solidcore::Transform::reflection`],
//! [`solidcore::Transform::concat`], [`solidcore::Transform::inverse`]); ops checks the
//! numbers and passes them on. Beside them, how far a point or a box reaches along a direction
//! ([`distance_along`], [`span_along`]), as the kernel measures it, a placed body's box along a
//! direction ([`extent_along`], [`along_own_axes`]), a placed flat face's offset
//! ([`square_plane_offset`]), whether a forward ray meets a padded box ([`ray_meets_box`]), a
//! point under a map ([`apply_point`]), parallelograms on a plane ([`rect_of_aspect`],
//! [`fit_aspect`], [`offset_quad`], [`parallelogram_point`]), and a direction turned to the
//! sense of another ([`same_sense`]). And a rational surface's control points under a map
//! ([`moved_net`]).

use solidcore::geom::affine_fit;
use solidcore::geom::certified::Verdict;
use solidcore::geom::extent3d::Extent3d;
use solidcore::math::AxisRefusal;
use solidcore::nurbs::math::CPoint;
use solidcore::nurbs::srf_basic::Surface;
use solidcore::query::api_queries::polyline_nearest_piece;
use solidcore::{Transform, Vec3};
use solidcore_convert::{record_vec3, vec3 as kernel_vec3};
use solidcore_record::Vec3 as RecordVec3;

use crate::body::REGULAR_RATIO;
use crate::{Error, Result};

/// An affine map in the row-vector convention of [`crate::Body::transform`].
pub type Matrix = [[f64; 4]; 4];

/// Whether every number of `v` is finite.
fn finite(v: &[f64]) -> bool {
    v.iter().all(|x| x.is_finite())
}

/// `v` as the kernel's vector.
fn vec3([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

/// The kernel's map, or [`Error::Argument`] for the numbers it refused.
fn taken(map: solidcore::Result<Transform>) -> Result<Matrix> {
    map.map(|t| t.m).map_err(|_| Error::Argument)
}

/// Signed volume scale, ignoring translation.
pub fn linear_determinant(matrix: &Matrix) -> f64 {
    cad_geom::affine::linear_determinant(matrix)
}

/// Unit direction with the input's sense, even for very large or very small axes.
pub fn directed_unit(axis: [f64; 3]) -> Option<[f64; 3]> {
    cad_geom::affine::directed_unit(axis)
}

/// Point carried by a displacement in the same frame.
pub fn translated_point(point: [f64; 3], by: [f64; 3]) -> [f64; 3] {
    cad_geom::affine::translated_point(point, by)
}

/// Compose the two axis-angle turns in application order.
pub fn compose_turn(
    first: [f64; 3],
    radians: f64,
    world: [f64; 3],
    turn: f64,
) -> Option<([f64; 3], f64)> {
    solidcore::math::compose_turn(vec3(first), radians, vec3(world), turn)
        .map(|(axis, angle)| (axis.to_array(), angle))
}

/// The move by `by`.
///
/// # Errors
/// [`Error::Argument`] for a number not finite.
pub fn translation(by: [f64; 3]) -> Result<Matrix> {
    cad_geom::affine::translation(by).map_err(|_| Error::Argument)
}

/// The turn by `angle` radians, right-handed about `axis`, about the line through `point`
/// along `axis` (any length but none).
///
/// # Errors
/// [`Error::Argument`] for a point, axis or angle not finite, or an axis of no length.
pub fn rotation(point: [f64; 3], axis: [f64; 3], angle: f64) -> Result<Matrix> {
    cad_geom::affine::rotation(point, axis, angle).map_err(|_| Error::Argument)
}

/// Whether a map is a rotation or reflection and a translation, with the caller's
/// axis and homogeneous-entry tolerances. Non-finite maps or invalid tolerances are false.
pub fn is_rigid(matrix: &Matrix, axis_tol: f64, affine_tol: f64) -> bool {
    Transform { m: *matrix }.is_rigid(axis_tol, affine_tol)
}

/// The change between two source placements in a sketch's orthonormal plane frame.
/// Returns none for an unchanged map, a singular source frame, a tilt or an in-plane
/// reflection. A normal translation does not change the projected shape.
pub fn projection_motion(
    seen: &Matrix,
    now: &Matrix,
    origin: [f64; 3],
    x: [f64; 3],
    y: [f64; 3],
) -> Option<([[f64; 2]; 2], [f64; 2])> {
    let inverse = Transform { m: *seen }.inverse().ok()?;
    let moved = inverse.concat(&Transform { m: *now });
    let (a, b) = moved.plane_motion(vec3(origin), vec3(x), vec3(y), 1e-9, 1e-12)?;
    Some((a, b.to_array()))
}

/// The orthonormal axes along `x` and in the plane of `x` and `y` (on `y`'s side),
/// using the kernel's [`Transform::orthonormal_frame`]. If `y` is parallel to `x` or has
/// no length, the kernel chooses a perpendicular direction. This restores a unit frame after
/// carrying its axes through a rigid motion.
///
/// # Errors
/// [`Error::Argument`] for non-finite axes or an axis the kernel refuses.
pub fn orthonormal_axes(x: [f64; 3], y: [f64; 3]) -> Result<[[f64; 3]; 2]> {
    if !finite(&x) || !finite(&y) {
        return Err(Error::Argument);
    }
    let [x, y] = Transform::orthonormal_frame(vec3(x), vec3(y)).map_err(|_| Error::Argument)?;
    Ok([[x.x, x.y, x.z], [y.x, y.y, y.z]])
}

/// The axes `x` and `y` of a frame whose normal runs along `d`, through the kernel's
/// [`Transform::frame_axes`]: `x` is the unit cross product of `v`'s part square to `d` with `d`
/// and `y = d × x`, so both are unit and square to `d` within a few ulps, `x × y` runs along `d`,
/// and `y` along `v`'s part square to `d`. Any finite lengths are taken.
///
/// # Errors
/// [`Error::Argument`] for a number not finite, a `d` or `v` of no length, or a `v` whose part
/// square to `d` is no longer than its own rounding ([`solidcore::math::FRAME_LEAN`], 16 ulps):
/// `y` would follow the rounding and not `v`. Past that, `y`'s direction is off `v`'s part square
/// to `d` by about `4ε / sin`; a caller that needs it closer compares that sine itself.
pub fn frame_axes(d: [f64; 3], v: [f64; 3]) -> Result<[[f64; 3]; 2]> {
    cad_geom::affine::frame_axes(d, v).ok_or(Error::Argument)
}

/// The unit axes X, Y and Z of a coordinate system, through the kernel's
/// [`Transform::coordinate_axes`]: X along the part of `x` square to `z` (without one, the
/// model's X, or its Y when Z runs along X), and Y = Z × X.
///
/// # Errors
/// [`Error::Argument`] for a number not finite, a direction of no length, or an `x` along `z`
/// ([`solidcore::math::AXIS_LEAN`]).
pub fn coordinate_axes(z: [f64; 3], x: Option<[f64; 3]>) -> Result<[[f64; 3]; 3]> {
    Transform::coordinate_axes(vec3(z), x.map(vec3))
        .map(|axes| axes.map(Vec3::to_array))
        .ok_or(Error::Argument)
}

/// How far `at` is from the nearest piece of the polyline `line`, and that piece's unit
/// direction, through the kernel's [`polyline_nearest_piece`]. `None` without a piece of some
/// length, or for a number not finite.
pub fn nearest_piece(line: &[[f64; 3]], at: [f64; 3]) -> Option<(f64, [f64; 3])> {
    let points: Vec<Vec3> = line.iter().copied().map(vec3).collect();
    let (distance, direction) = polyline_nearest_piece(vec3(at), &points).ok()??;
    Some((distance, direction.to_array()))
}

/// A plane's axes `x` and `y` with the coordinates smaller than `noise` dropped, each unit
/// again, through [`Transform::axis_squared_frame`]: a flat face's plane, tilted only by
/// rounding, made exactly square to the world axes it lies along. `None` when the kernel finds
/// nothing sound to give (axes not finite, of no length or parallel once cleaned, or a bad
/// `noise`); the caller keeps its own axes then.
pub fn axis_squared_axes(x: [f64; 3], y: [f64; 3], noise: f64) -> Option<[[f64; 3]; 2]> {
    let [x, y] = Transform::axis_squared_frame(vec3(x), vec3(y), noise)?;
    Some([[x.x, x.y, x.z], [y.x, y.y, y.z]])
}

/// Signed angle about unit `normal`, from unit `start` to unit `end`, in radians.
/// Calls [`Vec3::signed_unit_angle`], including its positive choice for a half turn.
///
/// # Errors
/// [`Error::Refused`] for non-finite, non-unit or non-perpendicular directions,
/// retaining the kernel routine and reason.
pub fn signed_unit_angle(normal: [f64; 3], start: [f64; 3], end: [f64; 3]) -> Result<f64> {
    vec3(normal)
        .signed_unit_angle(vec3(start), vec3(end))
        .map_err(crate::error::status)
}

/// Carry planar axes by a rigid `matrix`, keeping UV scales and keeping square source
/// axes square, through [`Transform::rigid_plane_axes`]. The caller establishes that the
/// matrix is a rigid motion; skew source axes retain their parametrisation.
///
/// # Errors
/// [`Error::Argument`] for axes or a map the kernel refuses.
pub fn rigid_plane_axes(matrix: &Matrix, u: [f64; 3], v: [f64; 3]) -> Result<[[f64; 3]; 2]> {
    let [u, v] = Transform { m: *matrix }
        .rigid_plane_axes(vec3(u), vec3(v))
        .map_err(|_| Error::Argument)?;
    Ok([[u.x, u.y, u.z], [v.x, v.y, v.z]])
}

/// Carry a plane given by its origin and two points through a rigid motion, as an origin
/// and axes, through [`Transform::rigid_plane_through`]. The caller establishes a rigid map.
///
/// # Errors
/// [`Error::Argument`] for coordinates or a map the kernel refuses.
pub fn rigid_plane_through(
    matrix: &Matrix,
    origin: [f64; 3],
    u: [f64; 3],
    v: [f64; 3],
) -> Result<([f64; 3], [[f64; 3]; 2])> {
    let (o, [u, v]) = Transform { m: *matrix }
        .rigid_plane_through(vec3(origin), vec3(u), vec3(v))
        .map_err(|_| Error::Argument)?;
    Ok(([o.x, o.y, o.z], [[u.x, u.y, u.z], [v.x, v.y, v.z]]))
}

/// The control points `[x w, y w, z w, w]` of a rational surface with knots `u_knots` and
/// `v_knots`, each taken by `moved`, an affine map that keeps the weight; a cone's apex is taken
/// once and stays one point ([`Surface::map_points`]).
///
/// # Errors
/// [`Error::Argument`] for a net that is no surface over its knots.
pub fn moved_net(
    u_knots: &[f64],
    v_knots: &[f64],
    net: &[Vec<[f64; 4]>],
    moved: impl Fn([f64; 4]) -> [f64; 4],
) -> Result<Vec<Vec<[f64; 4]>>> {
    let degree = |knots: &[f64], count: usize| {
        let order = knots.len().checked_sub(count);
        order.and_then(|o| o.checked_sub(1)).ok_or(Error::Argument)
    };
    let p = degree(u_knots, net.len())?;
    let q = degree(v_knots, net.first().map_or(0, Vec::len))?;
    let point = |[x, y, z, w]: [f64; 4]| CPoint::new(x, y, z, w);
    let rows = net
        .iter()
        .map(|row| row.iter().copied().map(point).collect())
        .collect();
    let mut surface = Surface::new(rows, p, q, u_knots.to_vec(), v_knots.to_vec())
        .map_err(|_| Error::Argument)?;
    surface
        .map_points(|c| Ok(point(moved([c.x, c.y, c.z, c.w]))))
        .map_err(|_| Error::Argument)?;
    let numbers = |row: &[CPoint]| row.iter().map(|c| [c.x, c.y, c.z, c.w]).collect();
    Ok(surface.rows().map(numbers).collect())
}

/// The plane through `origin` with the unit, square axes `x` and `y` brought onto the line
/// through `at` along the unit direction `dir`, through [`solidcore::math::plane_onto_line`]:
/// tilted by the least turn that makes it parallel to the line, then moved along its normal until
/// it holds the line; a plane that already holds it comes back unchanged. The new origin and axes;
/// `None` for a number not finite or a line square to the plane (within
/// [`solidcore::math::PLANE_ONTO_LINE_SQUARE_SIN`] of its normal).
pub fn plane_onto_line(
    origin: [f64; 3],
    x: [f64; 3],
    y: [f64; 3],
    at: [f64; 3],
    dir: [f64; 3],
) -> Option<([f64; 3], [[f64; 3]; 2])> {
    let (o, x, y) =
        solidcore::math::plane_onto_line(vec3(origin), vec3(x), vec3(y), vec3(at), vec3(dir))?;
    Some(([o.x, o.y, o.z], [[x.x, x.y, x.z], [y.x, y.y, y.z]]))
}

/// The scale by `factor` in every direction about `centre`, which it keeps.
///
/// # Errors
/// [`Error::Argument`] for a centre not finite, or a factor not finite and positive (a mirror
/// is [`reflection`]).
pub fn scaling(centre: [f64; 3], factor: f64) -> Result<Matrix> {
    if factor.is_nan() || factor <= 0.0 {
        return Err(Error::Argument);
    }
    taken(Transform::uniform_scaling(vec3(centre), factor))
}

/// The mirror in the plane through `origin` square to `normal` (any length but none).
///
/// # Errors
/// [`Error::Argument`] for an origin or normal not finite, or a normal of no length.
pub fn reflection(origin: [f64; 3], normal: [f64; 3]) -> Result<Matrix> {
    taken(Transform::reflection(vec3(origin), vec3(normal)))
}

/// `first`, then `second` (`p·A1 + t1`, then that `·A2 + t2`): steps stacked into one map.
///
/// # Errors
/// [`Error::Argument`] for a map with a number not finite, given or made.
pub fn then(first: &Matrix, second: &Matrix) -> Result<Matrix> {
    cad_geom::affine::then(first, second).map_err(|_| Error::Argument)
}

/// The map that undoes `matrix` (same convention): `then(matrix, inverse(matrix))` is the
/// identity to rounding.
///
/// # Errors
/// [`Error::Argument`] for a matrix [`solidcore::Transform::is_regular`] does not prove regular at
/// [`REGULAR_RATIO`] (as [`crate::Body::transform`] refuses it).
pub fn inverse(matrix: &Matrix) -> Result<Matrix> {
    let map = Transform { m: *matrix };
    if map.is_regular(REGULAR_RATIO) != Verdict::Yes {
        return Err(Error::Argument);
    }
    taken(map.inverse())
}

/// The kernel's inverse of `matrix`, without [`inverse`]'s check that the map is regular first.
pub fn inverse_unchecked(matrix: &Matrix) -> Result<Matrix> {
    taken(Transform { m: *matrix }.inverse())
}

/// The rigid or affine map that takes every source point to its supplied target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fit {
    /// A translation or rotation preserves all pair distances.
    Rigid(Matrix),
    /// A proper affine map includes a non-rigid stretch.
    Affine(Matrix),
}

/// Match ordered points to a proper rigid or affine map, when one fits all the pairs.
pub fn fit_between(from: &[RecordVec3], to: &[RecordVec3]) -> Option<Fit> {
    if from.len() != to.len() {
        return None;
    }
    let pairs = from
        .iter()
        .zip(to)
        .map(|(&p, &q)| (kernel_vec3(p), kernel_vec3(q)));
    Some(match affine_fit::between(pairs)? {
        affine_fit::Fit::Rigid(map) => Fit::Rigid(map.m),
        affine_fit::Fit::Affine(map) => Fit::Affine(map.m),
    })
}

/// Rotate about the line through `origin`, then translate, with editor axis tolerances.
pub fn rigid_motion(
    translation: RecordVec3,
    origin: RecordVec3,
    axis: RecordVec3,
    angle: f64,
) -> Result<Matrix> {
    affine_fit::rigid_motion(
        kernel_vec3(translation),
        kernel_vec3(origin),
        kernel_vec3(axis),
        angle,
        1e-12,
    )
    .map(|map| map.m)
    .ok_or(Error::Argument)
}

/// Check the axes of a proper orthonormal frame at a caller's tolerance.
pub fn proper_axes(axes: [RecordVec3; 3], tolerance: f64) -> bool {
    affine_fit::proper_axes(axes.map(kernel_vec3), tolerance)
}

/// Orthonormalise the first two directions of an affine image of a frame.
pub fn mapped_axes(matrix: &Matrix, axes: [RecordVec3; 3]) -> Option<[RecordVec3; 3]> {
    affine_fit::mapped_axes(&Transform { m: *matrix }, axes.map(kernel_vec3))
        .map(|axes| axes.map(record_vec3))
}

/// Build a frame's matrix from its supplied axes and origin.
pub fn from_frame(origin: RecordVec3, axes: [RecordVec3; 3]) -> Matrix {
    affine_fit::from_frame(kernel_vec3(origin), axes.map(kernel_vec3)).m
}

/// Map a point using a qualified affine matrix.
pub fn point(matrix: &Matrix, point: RecordVec3) -> RecordVec3 {
    let map = Transform { m: *matrix };
    record_vec3(affine_fit::point(&map, kernel_vec3(point)))
}

/// Map a displacement using a qualified affine matrix.
pub fn vector(matrix: &Matrix, vector: RecordVec3) -> RecordVec3 {
    record_vec3(affine_fit::vector(
        &Transform { m: *matrix },
        kernel_vec3(vector),
    ))
}

/// Resolve a vector's components in a qualified orthonormal frame.
pub fn frame_vector(axes: [RecordVec3; 3], vector: RecordVec3) -> RecordVec3 {
    record_vec3(affine_fit::frame_vector(
        axes.map(kernel_vec3),
        kernel_vec3(vector),
    ))
}

/// Resolve a point relative to a qualified orthonormal frame and its origin.
pub fn frame_point(origin: RecordVec3, axes: [RecordVec3; 3], point: RecordVec3) -> RecordVec3 {
    record_vec3(affine_fit::frame_point(
        kernel_vec3(origin),
        axes.map(kernel_vec3),
        kernel_vec3(point),
    ))
}

/// Express a line's point and direction in the local coordinates of a frame that maps
/// local coordinates to world coordinates. The kernel applies translation only to the point.
/// # Errors
/// Returns an argument error for an invalid frame or a non-finite mapped coordinate.
pub fn line_in_frame(
    frame: &Matrix,
    origin: [f64; 3],
    direction: [f64; 3],
) -> Result<([f64; 3], [f64; 3])> {
    let map = Transform { m: inverse(frame)? };
    let (origin, direction) = map.transform_line(vec3(origin), vec3(direction));
    let origin = [origin.x, origin.y, origin.z];
    let direction = [direction.x, direction.y, direction.z];
    if !finite(&origin) || !finite(&direction) {
        return Err(Error::Argument);
    }
    Ok((origin, direction))
}

/// Orient an undirected axis by its largest component.
pub fn canonical_axis_direction(direction: [f64; 3]) -> [f64; 3] {
    vec3(direction).canonical_axis_direction().to_array()
}

/// The unit direction of an undirected axis, oriented by its largest component as
/// [`canonical_axis_direction`] orients it. `None` for a direction no longer than
/// `min_length` or one that is not finite.
#[must_use]
pub fn unit_axis_direction(direction: [f64; 3], min_length: f64) -> Option<[f64; 3]> {
    vec3(direction)
        .unit_axis_direction(min_length)
        .map(Vec3::to_array)
}

/// Carry a definition's axis into world coordinates, orient it there, and express it in the
/// authoring frame using the supplied world-to-author map.
/// # Errors
/// Returns an argument error for coordinates or a direction the kernel refuses.
pub fn placed_axis(
    definition_to_world: &Matrix,
    world_to_author: &Matrix,
    origin: [f64; 3],
    direction: [f64; 3],
) -> Result<([f64; 3], [f64; 3])> {
    let (origin, direction) = (Transform {
        m: *definition_to_world,
    })
    .transform_canonical_axis(vec3(origin), vec3(direction))
    .map_err(|_| Error::Argument)?;
    let (origin, direction) = (Transform {
        m: *world_to_author,
    })
    .transform_line(origin, direction);
    let (origin, direction) = (origin.to_array(), direction.to_array());
    if !finite(&origin) || !finite(&direction) {
        return Err(Error::Argument);
    }
    Ok((origin, direction))
}

/// How far `point` stands from `origin` along `direction`: the dot product of `point - origin`
/// with `direction`, which is as many lengths as `direction` is long (a unit direction gives
/// the distance itself). Negative behind `origin`.
pub fn distance_along(origin: [f64; 3], direction: [f64; 3], point: [f64; 3]) -> f64 {
    cad_geom::affine::distance_along(origin, direction, point)
}

/// `point` under `matrix` (the row-vector convention above: `p·A + t`), through
/// [`Transform::transform_points`].
pub fn apply_point(matrix: &Matrix, point: [f64; 3]) -> [f64; 3] {
    cad_geom::affine::apply_point(matrix, point)
}

/// The translation that brings `from` to `to`.
///
/// # Errors
/// [`Error::Argument`] for a displacement that is not finite.
pub fn translation_between(from: [f64; 3], to: [f64; 3]) -> Result<Matrix> {
    cad_geom::affine::translation_between(from, to).map_err(|_| Error::Argument)
}

/// The corners of a parallelogram on a plane, in that plane's coordinates, through
/// [`solidcore::math::rect_of_aspect`]: its bottom edge from `bl` to `br`, its top-left corner
/// `top_left` when it may stretch, else `aspect` (height over width) times as high as wide with
/// its top on the left of the bottom edge. Bottom-left, bottom-right, top-right, top-left;
/// `None` for corners that give no area.
pub fn rect_of_aspect(
    bl: [f64; 2],
    br: [f64; 2],
    top_left: Option<[f64; 2]>,
    aspect: f64,
) -> Option<[[f64; 2]; 4]> {
    let on = |[x, y]: [f64; 2]| Vec3::new(x, y, 0.0);
    let corners = solidcore::math::rect_of_aspect(
        on(bl),
        on(br),
        top_left.map(on),
        Vec3::new(0.0, 0.0, 1.0),
        aspect,
    )?;
    Some(corners.map(|p| [p.x, p.y]))
}

/// An axis-aligned rectangle corner from the kernel's [`solidcore::math::rectangle_corner`].
/// Sizes are full side lengths; a single size defines a square, and two sizes override it.
/// Normal rectangles may have a collapsed extent during placement. Returns `None` for invalid
/// sizes, non-finite or overflowing numbers, or a collapsed square.
pub fn rectangle_corner(
    a: [f64; 2],
    h: [f64; 2],
    centered: bool,
    square: bool,
    width: Option<f64>,
    height: Option<f64>,
) -> Option<[f64; 2]> {
    solidcore::math::rectangle_corner(a, h, centered, square, width, height)
}

/// A rectangle's base length and signed perpendicular cursor height, through
/// [`solidcore::math::rectangle_three_point_dimensions`]. A zero height is valid; a zero base,
/// non-finite input or overflowing arithmetic returns `None`.
pub fn rectangle_three_point_dimensions(
    a: [f64; 2],
    b: [f64; 2],
    h: [f64; 2],
) -> Option<(f64, f64)> {
    solidcore::math::rectangle_three_point_dimensions(a, b, h)
}

/// The four corners on an edge and the cursor's side, through
/// [`solidcore::math::rectangle_three_point`]. A square keeps the first edge's length;
/// otherwise the cursor sets the perpendicular height. `None` for collapsed or bad geometry.
pub fn rectangle_three_point(
    a: [f64; 2],
    b: [f64; 2],
    h: [f64; 2],
    square: bool,
) -> Option<[[f64; 2]; 4]> {
    solidcore::math::rectangle_three_point(a, b, h, square)
}

/// How a rectangle `aspect` (height over width) times as high as wide fits a frame pinned at `bl`,
/// `br` and `tl`, through [`solidcore::math::fit_aspect`]: its width, and whether the frame
/// stretches it. `None` for a frame with no area.
pub fn fit_aspect(bl: [f64; 3], br: [f64; 3], tl: [f64; 3], aspect: f64) -> Option<(f64, bool)> {
    solidcore::math::fit_aspect(vec3(bl), vec3(br), vec3(tl), aspect)
}

/// A quad's unit normal, its corners moved along that normal and its corners moved against it,
/// as [`offset_quad`] returns them.
pub type OffsetQuad = ([f64; 3], [[f64; 3]; 4], [[f64; 3]; 4]);

/// A quad offset `lift` from its own plane on both sides, through
/// [`solidcore::math::offset_quad`]: the quad's unit normal (bottom edge cross left edge), its
/// corners moved `lift` along that normal and its corners moved `lift` against it. `None` for
/// numbers not finite or corners with no area.
pub fn offset_quad(corners: [[f64; 3]; 4], lift: f64) -> Option<OffsetQuad> {
    let (n, front, back) = solidcore::math::offset_quad(corners.map(vec3), lift)?;
    let arr = |p: Vec3| [p.x, p.y, p.z];
    Some((arr(n), front.map(arr), back.map(arr)))
}

/// The point `s` along the edge `u` and `t` along the edge `v` of the parallelogram with a
/// corner at `corner`, through [`solidcore::math::parallelogram_point`].
pub fn parallelogram_point(corner: [f64; 3], u: [f64; 3], v: [f64; 3], s: f64, t: f64) -> [f64; 3] {
    let p = solidcore::math::parallelogram_point(vec3(corner), vec3(u), vec3(v), s, t);
    [p.x, p.y, p.z]
}

/// How far the box from `min` to `max` (a body's box, say) reaches from `origin` along
/// `direction`, `[low, high]`: the least and the greatest [`distance_along`] of its points,
/// through [`Extent3d::span_along`].
///
/// # Errors
/// [`Error::Argument`] for a number not finite, or a reach not.
pub fn span_along(
    min: [f64; 3],
    max: [f64; 3],
    origin: [f64; 3],
    direction: [f64; 3],
) -> Result<[f64; 2]> {
    if !finite(&min) || !finite(&max) || !finite(&origin) || !finite(&direction) {
        return Err(Error::Argument);
    }
    let span = Extent3d::from_bounds(min[0], min[1], min[2], max[0], max[1], max[2])
        .span_along(vec3(origin), vec3(direction));
    if !finite(&span) {
        return Err(Error::Argument);
    }
    Ok(span)
}

/// The operation name of the refusals of [`extent_along`], [`along_own_axes`] and
/// [`square_plane_offset`].
const OP_AXIS: &str = "affine";

/// The reason of [`Error::Refused`] for a number not finite.
pub const REFUSED_NOT_FINITE: &str = "a number is not finite";
/// The reason of [`Error::Refused`] for an axis with no direction.
pub const REFUSED_ZERO_AXIS: &str = "the axis is zero";
/// The reason of [`Error::Refused`] for a placement that flattens space.
pub const REFUSED_FLAT_MAP: &str = "the placement flattens space";

/// The refusal as ops states it.
fn refused(why: AxisRefusal) -> Error {
    let reason = match why {
        AxisRefusal::NotFinite => REFUSED_NOT_FINITE,
        AxisRefusal::ZeroAxis => REFUSED_ZERO_AXIS,
        AxisRefusal::FlatMap => REFUSED_FLAT_MAP,
    };
    Error::Refused {
        operation: OP_AXIS,
        reason,
    }
}

/// How far the box from `min` to `max` (a body's own box) reaches along `axis`, a direction of
/// the outer frame (any length), once the body is placed by `placement`: the kernel's
/// [`solidcore::math::box_extent_along`]. Tight when `axis` runs along one of the body's own
/// axes ([`along_own_axes`]).
///
/// # Errors
/// [`Error::Refused`] with [`REFUSED_NOT_FINITE`] for a number not finite, [`REFUSED_ZERO_AXIS`]
/// for a zero `axis`, [`REFUSED_FLAT_MAP`] for a `placement` that flattens space.
pub fn extent_along(
    min: [f64; 3],
    max: [f64; 3],
    placement: &Matrix,
    axis: [f64; 3],
) -> Result<f64> {
    solidcore::math::box_extent_along(
        vec3(min),
        vec3(max),
        &Transform { m: *placement },
        vec3(axis),
    )
    .map_err(refused)
}

/// Whether `axis`, a direction of the outer frame, runs along one of the own axes of a body placed
/// by `placement`, through [`solidcore::math::axis_along_own_axes`].
///
/// # Errors
/// As [`extent_along`].
pub fn along_own_axes(placement: &Matrix, axis: [f64; 3]) -> Result<bool> {
    solidcore::math::axis_along_own_axes(&Transform { m: *placement }, vec3(axis)).map_err(refused)
}

/// Where a flat face (through `origin`, normal `normal`, in a body's own frame) of a body placed
/// by `placement` cuts `axis`, if square to it: `Some` of its offset along the unit `axis` from
/// the outer origin, `None` when it is not square to `axis` (or `origin` or `normal` is not
/// finite or the placed normal has no direction), through
/// [`solidcore::math::plane_offset_square_to`].
///
/// # Errors
/// As [`extent_along`], less the flat placement (it is not inverted).
pub fn square_plane_offset(
    placement: &Matrix,
    origin: [f64; 3],
    normal: [f64; 3],
    axis: [f64; 3],
) -> Result<Option<f64>> {
    solidcore::math::plane_offset_square_to(
        &Transform { m: *placement },
        vec3(origin),
        vec3(normal),
        vec3(axis),
    )
    .map_err(refused)
}

/// Whether the forward ray from `origin` along `direction` (`t >= 0`) meets the box from `min` to
/// `max` inflated by a conservative margin derived from its size and `tolerance`, through
/// [`Extent3d::meets_ray`]. Conservative on non-finite inputs (returns `true`).
#[must_use]
pub fn ray_meets_box(
    min: [f64; 3],
    max: [f64; 3],
    origin: [f64; 3],
    direction: [f64; 3],
    tolerance: f64,
) -> bool {
    let [min_x, min_y, min_z] = min;
    let [max_x, max_y, max_z] = max;
    Extent3d::from_bounds(min_x, min_y, min_z, max_x, max_y, max_z).meets_ray(
        vec3(origin),
        vec3(direction),
        tolerance,
    )
}

/// Whether `point` may lie within `reach` of a point the box from `min` to `max` holds up to the
/// rounding of working it out, through [`Extent3d::may_reach_point`]: `false` only when it lies
/// farther than that, with a margin for rounding, on some axis. Conservative (`true`) on an empty
/// box, numbers that are not finite, a negative `reach` and huge coordinates.
#[must_use]
pub fn point_may_reach_box(min: [f64; 3], max: [f64; 3], point: [f64; 3], reach: f64) -> bool {
    let [min_x, min_y, min_z] = min;
    let [max_x, max_y, max_z] = max;
    Extent3d::from_bounds(min_x, min_y, min_z, max_x, max_y, max_z)
        .may_reach_point(vec3(point), reach)
}

/// Where the forward ray from `origin` along `direction` enters the box from `min` to `max`,
/// inflated as [`ray_meets_box`] inflates it, through [`Extent3d::ray_entry`]: the distance
/// along the ray (whatever the length of `direction`), 0 from inside, `None` exactly where
/// [`ray_meets_box`] is `false`. No hit on what the box bounds is nearer, so a caller can fire
/// at boxes nearest entry first and stop at one that starts beyond its nearest hit.
/// Conservative on non-finite inputs (`Some(0.0)`).
#[must_use]
pub fn ray_box_entry(
    min: [f64; 3],
    max: [f64; 3],
    origin: [f64; 3],
    direction: [f64; 3],
    tolerance: f64,
) -> Option<f64> {
    let [min_x, min_y, min_z] = min;
    let [max_x, max_y, max_z] = max;
    Extent3d::from_bounds(min_x, min_y, min_z, max_x, max_y, max_z).ray_entry(
        vec3(origin),
        vec3(direction),
        tolerance,
    )
}

/// The axis-aligned box around the corners of the box `lo`..`hi` moved by `matrix`, through
/// [`Transform::transformed_box`]: it holds the moved box, a little larger for a turn. An empty box
/// (`lo` above `hi` on an axis) comes back as it is.
///
/// # Errors
/// [`Error::Argument`] for a matrix with a number not finite, a NaN bound (an empty box's
/// too), or a corner of a non-empty box that is not finite or does not map to finite numbers.
pub fn transformed_box(
    matrix: &Matrix,
    lo: [f64; 3],
    hi: [f64; 3],
) -> Result<([f64; 3], [f64; 3])> {
    if !finite(matrix.as_flattened()) || lo.iter().chain(&hi).any(|v| v.is_nan()) {
        return Err(Error::Argument);
    }
    if lo.iter().zip(&hi).any(|(l, h)| l > h) {
        return Ok((lo, hi));
    }
    if !finite(&lo) || !finite(&hi) {
        return Err(Error::Argument);
    }
    let (a, b) = Transform { m: *matrix }.transformed_box(vec3(lo), vec3(hi));
    let (a, b) = ([a.x, a.y, a.z], [b.x, b.y, b.z]);
    if !finite(&a) || !finite(&b) {
        return Err(Error::Argument);
    }
    Ok((a, b))
}

/// How far the turn in `matrix` (its rows 0 to 2; a translation in it is ignored) moves the
/// point `pivot` that it is about, as the move to add to the turn about the origin to make it
/// the turn about `pivot`, through [`Transform::pivot_displacement`].
///
/// # Errors
/// [`Error::Argument`] for a matrix or pivot with a number not finite, or a displacement not.
pub fn pivot_displacement(matrix: &Matrix, pivot: [f64; 3]) -> Result<[f64; 3]> {
    if !finite(matrix.as_flattened()) || !finite(&pivot) {
        return Err(Error::Argument);
    }
    let d = Transform { m: *matrix }.pivot_displacement(vec3(pivot));
    let d = [d.x, d.y, d.z];
    if !finite(&d) {
        return Err(Error::Argument);
    }
    Ok(d)
}

/// Cosine of the angle between two directions ([`cad_geom::affine::direction_cosine`]).
pub fn direction_cosine(a: [f64; 3], b: [f64; 3]) -> Option<f64> {
    cad_geom::affine::direction_cosine(a, b)
}

/// `direction`, reversed when it points more than a right angle away from `like`, through
/// [`Vec3::with_sense_of`]: a line's direction given the sense of another (a turn about an edge
/// found again keeps the sense it was picked with). `None` when either has no length or a
/// number not finite.
pub fn same_sense(direction: [f64; 3], like: [f64; 3]) -> Option<[f64; 3]> {
    let d = vec3(direction).with_sense_of(vec3(like))?;
    Some([d.x, d.y, d.z])
}

/// The least turn taking direction `from` onto `to`: the unit axis it turns about, along `from` ×
/// `to`, and its angle, 0 to pi. Where they are parallel or opposite (the cross product no longer
/// than 1e-9) the axis is one square to `from`, so a half turn about it reverses `from`. `None`
/// when either has no length or a number not finite.
pub fn turn_between(from: [f64; 3], to: [f64; 3]) -> Option<([f64; 3], f64)> {
    let (axis, angle) = vec3(from).least_turn_to(vec3(to))?;
    Some(([axis.x, axis.y, axis.z], angle))
}

/// Express a planar point in units of an axis-aligned chord, with its nose at x = 0, through the
/// kernel's [`solidcore::prism::transform::chord_coordinates`].
///
/// # Errors
/// [`crate::Error::Refused`] for a non-finite input, invalid chord or non-finite result.
pub fn chord_coordinates(
    point: solidcore_record::Vec2,
    leading_x: f64,
    trailing_x: f64,
) -> Result<solidcore_record::Vec2> {
    solidcore::prism::transform::chord_coordinates(
        solidcore_convert::vec2(point),
        leading_x,
        trailing_x,
    )
    .map(solidcore_convert::record_vec2)
    .map_err(crate::error::status)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The calls answered by cad-geom refuse in ops' own words, as they did before.
    #[test]
    fn cad_geom_refusals_read_as_ops_refusals() {
        assert_eq!(cad_geom::Refused.to_string(), Error::Argument.to_string());
        assert_eq!(translation([f64::NAN, 0.0, 0.0]), Err(Error::Argument));
        assert_eq!(
            translation_between([f64::MAX, 0.0, 0.0], [-f64::MAX, 0.0, 0.0]),
            Err(Error::Argument)
        );
        let big = [[f64::MAX; 4]; 4];
        assert_eq!(then(&big, &big), Err(Error::Argument));
    }

    /// tangency-labs/solidcraft#41119: the control points of a cone's apex stay one point under a
    /// map (its image times their weights, bit for bit), and every other one is what the map gives.
    /// Taken one by one the apex came out as several points at some of these sizes. A net whose
    /// knots do not fit it has only what the map gives.
    #[test]
    fn a_moved_nets_apex_stays_one_point() {
        let corner = std::f64::consts::FRAC_1_SQRT_2;
        let circle = [
            [1.0, 0.0, 1.0],
            [corner, corner, corner],
            [0.0, 1.0, 1.0],
            [-corner, corner, corner],
            [-1.0, 0.0, 1.0],
        ];
        let u = [0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0];
        let v = [0.0, 0.0, 1.0, 1.0];
        let mut apart = 0;
        for i in 1..=40 {
            let s = 250.0 * f64::from(i);
            let (radius, height) = (s, 2.4 * s);
            let net: Vec<Vec<[f64; 4]>> = circle
                .iter()
                .map(|&[x, y, w]| vec![[radius * x, radius * y, 0.0, w], [0.0, 0.0, height * w, w]])
                .collect();
            // the axis onto (0, -0.6, 0.8), the apex onto the origin
            let moved = |[x, y, z, w]: [f64; 4]| {
                [
                    x,
                    0.8 * y - 0.6 * z + w * (0.6 * height),
                    0.6 * y + 0.8 * z - w * (0.8 * height),
                    w,
                ]
            };
            let got = moved_net(&u, &v, &net, moved).unwrap();
            let apex = moved([0.0, 0.0, height, 1.0]);
            for (row, source) in got.iter().zip(&net) {
                assert_eq!(row[0], moved(source[0]), "radius {radius}");
                let w = source[1][3];
                assert_eq!(row[1], [apex[0] * w, apex[1] * w, apex[2] * w, w]);
                apart += usize::from(row[1] != moved(source[1]));
            }
        }
        assert!(apart > 0, "the map rounds the apex apart at some size");
        let net = vec![vec![[0.0, 0.0, 0.0, 1.0]; 2]; 5];
        for u in [&[][..], &[0.0; 5]] {
            assert_eq!(moved_net(u, &v, &net, |h| h), Err(Error::Argument));
        }
    }

    /// tangency-labs/solidcraft#41119: a ball's poles are one point too, but curves run into them,
    /// not lines, so each of their control points is what the map gives, bit for bit, as every other
    /// one is. Taken once, as an apex is, they come out with other last digits at some of these
    /// turns, and joins of turned ball parts depend on those digits.
    #[test]
    fn a_moved_balls_poles_are_taken_point_by_point() {
        let corner = std::f64::consts::FRAC_1_SQRT_2;
        let circle = [
            [1.0, 0.0, 1.0],
            [corner, corner, corner],
            [0.0, 1.0, 1.0],
            [-corner, corner, corner],
            [-1.0, 0.0, 1.0],
        ];
        // from pole to pole: the distance to the axis and the height, both times the weight
        let half = [
            [0.0, -1.0, 1.0],
            [corner, -corner, corner],
            [1.0, 0.0, 1.0],
            [corner, corner, corner],
            [0.0, 1.0, 1.0],
        ];
        let knots = [0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0];
        let radius = 6.0;
        let net: Vec<Vec<[f64; 4]>> = circle
            .iter()
            .map(|&[x, y, w]| {
                half.iter()
                    .map(|&[r, z, v]| [radius * r * x, radius * r * y, radius * z * w, v * w])
                    .collect()
            })
            .collect();
        let mut other = 0;
        for i in 1..=40 {
            // turned about the x axis, by the angle whose half has this tangent
            let half_tan = f64::from(i) / 41.0;
            let below = 1.0 + half_tan * half_tan;
            let (c, s) = ((1.0 - half_tan * half_tan) / below, 2.0 * half_tan / below);
            let moved = |[x, y, z, w]: [f64; 4]| [x, c * y - s * z, s * y + c * z, w];
            let got = moved_net(&knots, &knots, &net, moved).unwrap();
            for (row, source) in got.iter().zip(&net) {
                for (point, from) in row.iter().zip(source) {
                    assert_eq!(*point, moved(*from), "turn {i}");
                }
                for (from, z) in [(source[0], -radius), (source[4], radius)] {
                    let once = moved([0.0, 0.0, z, 1.0]).map(|a| a * from[3]);
                    other += usize::from(once != moved(from));
                }
            }
        }
        assert!(
            other > 0,
            "a pole taken once has other last digits at some turn"
        );
    }

    #[test]
    fn direction_cosine_uses_unit_directions() {
        assert_eq!(
            direction_cosine([0.0, 0.0, 2.0], [0.0, 0.0, 3.0]),
            Some(1.0)
        );
        assert_eq!(
            direction_cosine([0.0, 0.0, 2.0], [0.0, 0.0, -1.0]),
            Some(-1.0)
        );
        assert_eq!(direction_cosine([0.0; 3], [1.0, 0.0, 0.0]), None);
        assert_eq!(
            direction_cosine([f64::NAN, 0.0, 0.0], [1.0, 0.0, 0.0]),
            None
        );
    }

    /// A frame's axes along a direction: `y` keeps the part of `v` square to `d`, `x = y × d`;
    /// a `v` along `d` or a `d` of no length is refused.
    #[test]
    fn frame_axes_take_v_square_to_d_and_cross_them() {
        assert_eq!(
            frame_axes([0.0, 0.0, 2.0], [0.0, 3.0, 5.0]).unwrap(),
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
        );
        assert_eq!(
            frame_axes([0.0, 0.0, -1.0], [0.0, 1.0, 0.0]).unwrap(),
            [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
        );
        assert!(frame_axes([0.0, 0.0, 1.0], [0.0, 0.0, 3.0]).is_err());
        assert!(frame_axes([0.0, 0.0, 0.0], [0.0, 1.0, 0.0]).is_err());
    }

    /// A coordinate system's axes: X square to Z, Y = Z × X; without an X, the model's X, or its
    /// Y when Z runs along X; a right-handed unit frame whatever way Z points. An X along Z
    /// (either way), a direction of no length and one not finite are refused.
    #[test]
    fn coordinate_axes_square_x_to_z() {
        let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        let near = |got: [[f64; 3]; 3], want: [[f64; 3]; 3]| {
            let off = |(a, b): (&[f64; 3], &[f64; 3])| (0..3).any(|i| (a[i] - b[i]).abs() > 1e-15);
            assert!(!got.iter().zip(&want).any(off), "{got:?} is not {want:?}");
        };
        near(coordinate_axes([0.0, 0.0, 5.0], None).unwrap(), [x, y, z]);
        near(
            coordinate_axes(z, Some([3.0, 0.0, 4.0])).unwrap(),
            [x, y, z],
        );
        // Z down: Y = -Z × X = -Y.
        let (down, minus_y) = ([0.0, 0.0, -1.0], [0.0, -1.0, 0.0]);
        near(coordinate_axes(down, None).unwrap(), [x, minus_y, down]);
        // Z along X: X is the model's Y, and Y = X × Y = Z.
        near(coordinate_axes(x, None).unwrap(), [y, z, x]);
        for along in [z, down, [0.0; 3], [1e-10, 0.0, 1.0], [f64::NAN, 0.0, 0.0]] {
            assert!(coordinate_axes(z, Some(along)).is_err(), "{along:?}");
        }
        near(
            coordinate_axes(z, Some([1e-8, 0.0, 1.0])).unwrap(),
            [x, y, z],
        );
        assert!(coordinate_axes([0.0; 3], None).is_err());
    }

    /// The nearest piece of a bent line, past one of no length: (5, 1) is 1 from the first run,
    /// (12, 5) is 2 from the second, and (-3, 4) is 5 from the first one's start.
    #[test]
    fn the_nearest_piece_gives_its_distance_and_direction() {
        let (a, b, c) = ([0.0; 3], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0]);
        let line = [a, a, b, c];
        let (along_x, along_y) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        assert_eq!(nearest_piece(&line, [5.0, 1.0, 0.0]), Some((1.0, along_x)));
        assert_eq!(nearest_piece(&line, [12.0, 5.0, 0.0]), Some((2.0, along_y)));
        assert_eq!(nearest_piece(&line, [-3.0, 4.0, 0.0]), Some((5.0, along_x)));
        assert_eq!(nearest_piece(&[a, a], b), None);
        assert_eq!(nearest_piece(&line, [f64::NAN, 0.0, 0.0]), None);
    }

    /// brett19's probes on #22066: `v` the unit `d` leaned by `k` ulps along `p` square to it.
    /// Along `d` (and within its rounding) it is refused; from 65 ulps on, at a sine of 5e-7, and
    /// at 1e±300, `x` and `y` are unit and square to `d` and to each other within a few ulps.
    #[test]
    fn frame_axes_are_a_frame_for_any_v_taken_and_refuse_one_along_d() {
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        // d along the unit u, its frame checked against u
        let check = |d: [f64; 3], u: [f64; 3], v: [f64; 3]| {
            let [x, y] = frame_axes(d, v).unwrap();
            for (a, b, want) in [
                (x, x, 1.0),
                (y, y, 1.0),
                (x, y, 0.0),
                (x, u, 0.0),
                (y, u, 0.0),
            ] {
                assert!((dot(a, b) - want).abs() < 8.0 * f64::EPSILON, "{x:?} {y:?}");
            }
            // y along v's part square to d
            assert!(dot(y, v) > 0.0);
        };
        // (2, 3, 6) / 7 and (6, 2, -3) / 7: unit and square to each other
        let d = [2.0 / 7.0, 3.0 / 7.0, 6.0 / 7.0];
        let p = [6.0 / 7.0, 2.0 / 7.0, -3.0 / 7.0];
        let leaned = |k: f64| [0, 1, 2].map(|i| d[i] + k * f64::EPSILON * p[i]);
        assert!(frame_axes(d, d).is_err());
        assert!(frame_axes(d, d.map(|c| -2.0 * c)).is_err());
        for k in [65.0, 100.0, 1e3, 1e4, 5e-7 / f64::EPSILON, 1e11, 1e15] {
            check(d, d, leaned(k));
        }
        check([2e300, 3e300, 6e300], d, [1e300, 0.0, 0.0]);
        check([2e-300, 3e-300, 6e-300], d, [0.0, 0.0, 1e-300]);
    }

    /// A face's plane tilted by rounding comes back square to the axes; one tilted for real
    /// keeps its axes; parallel axes give `None`.
    #[test]
    fn plane_axes_tilted_by_rounding_come_back_square() {
        assert_eq!(
            axis_squared_axes([1.0, 0.0, 2e-15], [0.0, 1.0, -1e-15], 1e-12),
            Some([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]])
        );
        assert_eq!(
            axis_squared_axes([0.6, 0.0, 0.8], [0.0, 1.0, 0.0], 1e-12),
            Some([[0.6, 0.0, 0.8], [0.0, 1.0, 0.0]])
        );
        assert_eq!(
            axis_squared_axes([1.0, 0.0, 0.0], [1.0, 0.0, 0.0], 1e-12),
            None
        );
    }

    #[test]
    fn projection_motion_undoes_seen_before_applying_now() {
        let seen = translation([3.0, 4.0, 0.0]).unwrap();
        let now = [
            [0.0, 1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [10.0, 20.0, 0.0, 1.0],
        ];
        let motion = |seen: &Matrix, now: &Matrix| {
            projection_motion(seen, now, [0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0])
        };
        let (a, b) = motion(&seen, &now).unwrap();
        // Old point (3,4) is the source origin. It now projects to (10,20).
        assert_eq!(a, [[0.0, -1.0], [1.0, 0.0]]);
        assert_eq!(b, [14.0, 17.0]);
        assert_eq!(
            [
                a[0][0] * 3.0 + a[0][1] * 4.0 + b[0],
                a[1][0] * 3.0 + a[1][1] * 4.0 + b[1]
            ],
            [10.0, 20.0]
        );
        assert!(motion(&seen, &seen).is_none());
        let mut singular = seen;
        singular[0] = [0.0; 4];
        assert!(motion(&singular, &now).is_none());
        let mut hostile = now;
        hostile[3][1] = f64::INFINITY;
        assert!(motion(&seen, &hostile).is_none());
    }

    #[test]
    fn a_direction_takes_the_sense_of_another_and_none_without_length() {
        assert_eq!(
            same_sense([0.0, -2.0, 0.0], [0.1, 1.0, 0.0]),
            Some([0.0, 2.0, 0.0])
        );
        assert_eq!(
            same_sense([0.0, 2.0, 0.0], [0.1, 1.0, 0.0]),
            Some([0.0, 2.0, 0.0])
        );
        // Not parallel at all: still the sense of the nearer half.
        assert_eq!(
            same_sense([1.0, -1.0, 0.0], [0.0, 1.0, 0.0]),
            Some([-1.0, 1.0, 0.0])
        );
        assert_eq!(same_sense([0.0; 3], [0.0, 1.0, 0.0]), None);
        assert_eq!(same_sense([0.0, 1.0, 0.0], [0.0; 3]), None);
        assert_eq!(same_sense([f64::NAN, 1.0, 0.0], [0.0, 1.0, 0.0]), None);
    }

    #[test]
    fn the_least_turn_between_two_directions_is_about_their_cross_product() {
        let (axis, angle) = turn_between([1.0, 0.0, 0.0], [0.0, 2.0, 0.0]).unwrap();
        assert_eq!(axis, [0.0, 0.0, 1.0]);
        assert!((angle - std::f64::consts::FRAC_PI_2).abs() < 1e-15);
        assert_eq!(
            turn_between([0.0, 3.0, 0.0], [0.0, 1.0, 0.0]),
            Some(([0.0, 0.0, -1.0], 0.0))
        );
        // Opposite off the axes, with rounding noise: a half turn about an axis square to `from`.
        let from = [0.36, 0.48, 0.8];
        let to = [-0.36, -0.48, -0.800_000_000_000_000_2];
        let (axis, angle) = turn_between(from, to).unwrap();
        assert!((angle - std::f64::consts::PI).abs() < 1e-7, "{angle}");
        let along = axis[0] * from[0] + axis[1] * from[1] + axis[2] * from[2];
        let squared = axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2];
        assert!(
            along.abs() < 1e-12 && (squared - 1.0).abs() < 1e-12,
            "{axis:?}"
        );
        assert_eq!(turn_between([0.0; 3], [0.0, 1.0, 0.0]), None);
        assert_eq!(turn_between([0.0, 1.0, 0.0], [f64::NAN, 0.0, 0.0]), None);
    }

    #[test]
    fn signed_unit_angle_keeps_the_axis_order_and_half_turn_direction() {
        let (normal, start, end) = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        assert_eq!(
            signed_unit_angle(normal, start, end).unwrap(),
            std::f64::consts::FRAC_PI_2
        );
        assert_eq!(
            signed_unit_angle(normal, end, start).unwrap(),
            -std::f64::consts::FRAC_PI_2
        );
        assert_eq!(
            signed_unit_angle(normal, start, [-1.0, -5e-13, 0.0]).unwrap(),
            std::f64::consts::PI
        );
        assert_eq!(
            signed_unit_angle(start, normal, start),
            Err(Error::Refused {
                operation: "geom::vector3d::Vec3::signed_unit_angle",
                reason: "expected unit directions perpendicular to a unit normal",
            })
        );
    }

    /// The mirror in the plane y = 0.
    const MIRROR_Y: Matrix = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, -1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];

    const IDENTITY: Matrix = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];

    /// `p` under `m`, in the row-vector convention.
    fn apply(m: &Matrix, p: [f64; 3]) -> [f64; 3] {
        [0, 1, 2].map(|j| p[0] * m[0][j] + p[1] * m[1][j] + p[2] * m[2][j] + m[3][j])
    }

    fn near(a: [f64; 3], b: [f64; 3], tol: f64) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tol)
    }

    fn regular(m: &Matrix) -> bool {
        Transform { m: *m }.is_regular(REGULAR_RATIO) == Verdict::Yes
    }

    #[test]
    fn a_box_reaches_its_own_length_along_its_own_axis() {
        let (lo, hi) = ([0.0, 0.0, 0.0], [4.0, 2.0, 1.0]);
        assert_eq!(
            extent_along(lo, hi, &IDENTITY, [1.0, 0.0, 0.0]).unwrap(),
            4.0
        );
        assert_eq!(
            extent_along(lo, hi, &IDENTITY, [0.0, 5.0, 0.0]).unwrap(),
            2.0
        );
        assert!(along_own_axes(&IDENTITY, [0.0, 0.0, -3.0]).unwrap());
        // a move does not change how far it reaches
        let moved = translation([7.0, -3.0, 2.0]).unwrap();
        assert_eq!(extent_along(lo, hi, &moved, [1.0, 0.0, 0.0]).unwrap(), 4.0);
    }

    #[test]
    fn a_turned_box_is_read_along_the_axis_it_has() {
        let (lo, hi) = ([0.0, 0.0, 0.0], [4.0, 2.0, 1.0]);
        // a quarter turn about z takes the body's x to the outer y
        let turn = rotation([0.0; 3], [0.0, 0.0, 1.0], std::f64::consts::FRAC_PI_2).unwrap();
        assert!((extent_along(lo, hi, &turn, [0.0, 1.0, 0.0]).unwrap() - 4.0).abs() < 1e-12);
        assert!((extent_along(lo, hi, &turn, [1.0, 0.0, 0.0]).unwrap() - 2.0).abs() < 1e-12);
        assert!(along_own_axes(&turn, [0.0, 1.0, 0.0]).unwrap());
        // a slanted axis runs along none of the body's axes
        assert!(!along_own_axes(&turn, [1.0, 1.0, 0.0]).unwrap());
        assert!(!along_own_axes(&IDENTITY, [1.0, 1.0, 1.0]).unwrap());
    }

    #[test]
    fn a_zero_not_finite_axis_or_singular_placement_is_refused_by_the_extent_ops() {
        let (lo, hi) = ([0.0; 3], [1.0; 3]);
        let refusal = |e: Error| match e {
            Error::Refused { reason, .. } => reason,
            _ => "other",
        };
        let flat: Matrix = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        assert_eq!(
            refusal(extent_along(lo, hi, &IDENTITY, [0.0; 3]).unwrap_err()),
            REFUSED_ZERO_AXIS
        );
        assert_eq!(
            refusal(along_own_axes(&IDENTITY, [0.0; 3]).unwrap_err()),
            REFUSED_ZERO_AXIS
        );
        assert_eq!(
            refusal(extent_along(lo, hi, &flat, [1.0, 0.0, 0.0]).unwrap_err()),
            REFUSED_FLAT_MAP
        );
        assert_eq!(
            refusal(along_own_axes(&flat, [1.0, 0.0, 0.0]).unwrap_err()),
            REFUSED_FLAT_MAP
        );
        assert_eq!(
            refusal(extent_along(lo, hi, &IDENTITY, [f64::NAN, 0.0, 1.0]).unwrap_err()),
            REFUSED_NOT_FINITE
        );
        assert_eq!(
            refusal(
                extent_along([f64::NAN, 0.0, 0.0], hi, &IDENTITY, [1.0, 0.0, 0.0]).unwrap_err()
            ),
            REFUSED_NOT_FINITE
        );
        let mut bad = IDENTITY;
        bad[3][0] = f64::INFINITY;
        assert!(along_own_axes(&bad, [1.0, 0.0, 0.0]).is_err());
    }

    #[test]
    fn a_plane_square_to_the_axis_gives_its_offset_and_one_that_is_not_gives_none() {
        let z = [0.0, 0.0, 1.0];
        let at = |m: &Matrix, origin, normal, axis| {
            square_plane_offset(m, origin, normal, axis).unwrap()
        };
        // a face at z = 3 with a normal along z, any length of axis
        assert_eq!(
            at(
                &IDENTITY,
                [1.0, 1.0, 3.0],
                [0.0, 0.0, -2.0],
                [0.0, 0.0, 4.0]
            ),
            Some(3.0)
        );
        // sideways to the axis: not square
        assert_eq!(at(&IDENTITY, [0.0; 3], [1.0, 0.0, 0.0], z), None);
        assert_eq!(at(&IDENTITY, [0.0; 3], [0.0, 1.0, 1.0], z), None);
        // a placement that moves and turns: the face z = 1 of a body turned a quarter about x
        // faces along -y, and the body moved by 5 along y puts it at y = 5 - 1
        let turn = rotation([0.0; 3], [1.0, 0.0, 0.0], std::f64::consts::FRAC_PI_2).unwrap();
        let placed = then(&turn, &translation([0.0, 5.0, 0.0]).unwrap()).unwrap();
        let off = at(&placed, [0.0, 0.0, 1.0], z, [0.0, 1.0, 0.0]).unwrap();
        assert!((off - 4.0).abs() < 1e-12);
        assert_eq!(at(&placed, [0.0, 0.0, 1.0], z, [0.0, 0.0, 1.0]), None);
        // no direction to the normal, or not finite: not a face to take
        assert_eq!(at(&IDENTITY, [0.0; 3], [0.0; 3], z), None);
        assert_eq!(at(&IDENTITY, [f64::NAN, 0.0, 0.0], z, z), None);
        // a zero or not finite axis is refused
        assert!(square_plane_offset(&IDENTITY, [0.0; 3], z, [0.0; 3]).is_err());
        assert!(square_plane_offset(&IDENTITY, [0.0; 3], z, [f64::NAN, 0.0, 1.0]).is_err());
    }

    #[test]
    fn a_line_uses_the_frames_inverse_and_only_its_point_is_translated() {
        let frame = [
            [0.0, 1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [10.0, 20.0, 30.0, 1.0],
        ];
        let origin = [8.0, 21.0, 33.0];
        let direction = [-5.0, 4.0, 6.0];
        assert_eq!(
            line_in_frame(&IDENTITY, origin, direction).unwrap(),
            (origin, direction)
        );
        assert_eq!(
            line_in_frame(&frame, origin, direction).unwrap(),
            ([1.0, 2.0, 3.0], [4.0, 5.0, 6.0])
        );
        assert_eq!(
            line_in_frame(&[[0.0; 4]; 4], origin, direction),
            Err(Error::Argument)
        );
    }

    #[test]
    fn a_placed_axis_is_oriented_in_world_before_entering_the_author_frame() {
        let source = [
            [0.0, 1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [10.0, 20.0, 30.0, 1.0],
        ];
        let target_inverse = [
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, -1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [8.0, 21.0, -33.0, 1.0],
        ];
        let point = [1.0, 2.0, 3.0];
        for direction in [[-4.0, 0.0, 0.0], [4.0, 0.0, 0.0]] {
            assert_eq!(
                placed_axis(&source, &target_inverse, point, direction).unwrap(),
                ([0.0; 3], [0.0, -1.0, 0.0])
            );
        }
        assert_eq!(
            placed_axis(&source, &target_inverse, point, [0.0; 3]),
            Err(Error::Argument)
        );
        assert_eq!(
            placed_axis(&source, &target_inverse, [f64::NAN; 3], [1.0; 3]),
            Err(Error::Argument)
        );
    }

    #[test]
    fn a_mirror_in_y_0_is_the_mirror_matrix_and_twice_is_the_identity() {
        assert_eq!(reflection([0.0; 3], [0.0, 1.0, 0.0]).unwrap(), MIRROR_Y);
        // any length of an axis normal, any origin on its plane's side: exact
        for (origin, normal) in [
            ([3.0, 5.0, -2.0], [0.0, 4.0, 0.0]),
            ([1.0, 2.0, 7.5], [0.0, 0.0, -1.0]),
            ([-6.0, 0.0, 1.0], [2.0, 0.0, 0.0]),
        ] {
            let m = reflection(origin, normal).unwrap();
            assert!(regular(&m));
            assert_eq!(then(&m, &m).unwrap(), IDENTITY);
        }
    }

    #[test]
    fn the_displacement_of_a_pivot_is_what_a_turn_about_it_adds() {
        let q = std::f64::consts::FRAC_PI_2;
        let about_origin = rotation([0.0; 3], [0.0, 0.0, 1.0], q).unwrap();
        let pivot = [0.0, 10.0, 0.0];
        let d = pivot_displacement(&about_origin, pivot).unwrap();
        // The turn about the pivot is the turn about the origin, then this move.
        let about_pivot = rotation(pivot, [0.0, 0.0, 1.0], q).unwrap();
        for p in [[1.0, 0.5, 0.5], [-3.0, 2.0, 7.0]] {
            let turned = apply(&about_origin, p);
            assert!(near(
                [turned[0] + d[0], turned[1] + d[1], turned[2] + d[2]],
                apply(&about_pivot, p),
                1e-12
            ));
        }
        assert_eq!(pivot_displacement(&IDENTITY, pivot).unwrap(), [0.0; 3]);
        assert_eq!(
            pivot_displacement(&about_origin, [f64::NAN, 0.0, 0.0]),
            Err(Error::Argument)
        );
    }

    #[test]
    fn transformed_box_holds_the_moved_box_and_refuses_numbers_not_finite() {
        let turn = then(
            &rotation([0.0; 3], [0.0, 0.0, 1.0], std::f64::consts::FRAC_PI_2).unwrap(),
            &translation([10.0, 20.0, 30.0]).unwrap(),
        )
        .unwrap();
        let (lo, hi) = transformed_box(&turn, [0.0; 3], [1.0, 2.0, 3.0]).unwrap();
        assert!(near(lo, [8.0, 20.0, 30.0], 1e-12) && near(hi, [10.0, 21.0, 33.0], 1e-12));
        let empty = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        assert_eq!(transformed_box(&turn, empty.0, empty.1).unwrap(), empty);
        assert!(transformed_box(&turn, [f64::NAN, 0.0, 0.0], [1.0; 3]).is_err());
        // a NaN on one axis is refused even when another axis is reversed (empty)
        assert!(transformed_box(&IDENTITY, [1.0, f64::NAN, 0.0], [0.0, 1.0, 1.0]).is_err());
        assert!(transformed_box(&IDENTITY, [1.0, 0.0, 0.0], [0.0, 1.0, f64::NAN]).is_err());
        let mut bad = IDENTITY;
        bad[3][0] = f64::NAN;
        assert!(transformed_box(&bad, [0.0; 3], [1.0; 3]).is_err());
    }

    #[test]
    fn a_quarter_turn_about_z_takes_x_to_y_and_a_turn_keeps_its_line() {
        let q = std::f64::consts::FRAC_PI_2;
        let m = rotation([0.0; 3], [0.0, 0.0, 1.0], q).unwrap();
        assert!(regular(&m));
        assert!(near(apply(&m, [1.0, 0.0, 0.0]), [0.0, 1.0, 0.0], 1e-15));
        assert!(near(apply(&m, [0.0, 1.0, 0.0]), [-1.0, 0.0, 0.0], 1e-15));
        // about the line through (10, 0, 0) along a slanted axis: the line's points stay
        let m = rotation([10.0, 0.0, 0.0], [1.0, 2.0, 2.0], 0.7).unwrap();
        assert!(regular(&m));
        assert!(near(apply(&m, [10.0, 0.0, 0.0]), [10.0, 0.0, 0.0], 1e-13));
        assert!(near(apply(&m, [13.0, 6.0, 6.0]), [13.0, 6.0, 6.0], 1e-12));
    }

    #[test]
    fn a_scale_keeps_its_centre_and_moves_stack() {
        let c = [1.0, -2.0, 3.0];
        let m = scaling(c, 2.5).unwrap();
        assert!(regular(&m));
        assert!(near(apply(&m, c), c, 1e-14));
        assert!(near(apply(&m, [2.0, -2.0, 3.0]), [3.5, -2.0, 3.0], 1e-14));
        let (a, b) = ([1.5, -2.0, 3.0], [0.25, 4.0, -1.0]);
        let sum = [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
        let stacked = then(&translation(a).unwrap(), &translation(b).unwrap()).unwrap();
        assert_eq!(stacked, translation(sum).unwrap());
        assert!(regular(&stacked));
    }

    #[test]
    fn a_map_then_its_inverse_is_the_identity_and_a_mirror_is_its_own() {
        let turn = rotation([1.0, 2.0, 3.0], [1.0, -2.0, 2.0], 0.7).unwrap();
        let map = then(&turn, &translation([4.0, -5.0, 6.0]).unwrap()).unwrap();
        let size = map.iter().flatten().fold(1.0_f64, |a, x| a.max(x.abs()));
        for m in [
            map,
            then(&map, &scaling([-1.0, 0.5, 2.0], 2.5).unwrap()).unwrap(),
            reflection([0.5, -1.0, 3.0], [1.0, 1.0, 1.0]).unwrap(),
        ] {
            let inv = inverse(&m).unwrap();
            assert!(regular(&inv));
            for back in [then(&m, &inv).unwrap(), then(&inv, &m).unwrap()] {
                let off = back
                    .iter()
                    .flatten()
                    .zip(IDENTITY.iter().flatten())
                    .fold(0.0_f64, |a, (x, y)| a.max((x - y).abs()));
                assert!(off <= 1e-15 * size * 4.0, "{back:?}");
            }
        }
        let mirror = reflection([3.0, 5.0, -2.0], [0.0, 4.0, 0.0]).unwrap();
        assert_eq!(inverse(&mirror).unwrap(), mirror);
        let mut flat = IDENTITY;
        flat[1] = [0.0; 4];
        assert_eq!(inverse(&flat), Err(Error::Argument));
        let mut nan = IDENTITY;
        nan[3][0] = f64::NAN;
        assert_eq!(inverse(&nan), Err(Error::Argument));
    }

    #[test]
    fn numbers_not_finite_or_of_no_size_are_refused() {
        assert_eq!(translation([f64::NAN, 0.0, 0.0]), Err(Error::Argument));
        assert_eq!(rotation([0.0; 3], [0.0; 3], 1.0), Err(Error::Argument));
        assert_eq!(
            rotation([0.0; 3], [0.0, 0.0, 1.0], f64::INFINITY),
            Err(Error::Argument)
        );
        assert_eq!(scaling([0.0; 3], 0.0), Err(Error::Argument));
        assert_eq!(scaling([0.0; 3], -1.0), Err(Error::Argument));
        assert_eq!(scaling([0.0; 3], f64::NAN), Err(Error::Argument));
        assert_eq!(scaling([f64::NAN, 0.0, 0.0], 2.0), Err(Error::Argument));
        assert_eq!(reflection([0.0; 3], [0.0; 3]), Err(Error::Argument));
        assert_eq!(
            reflection([0.0, f64::NAN, 0.0], [0.0, 1.0, 0.0]),
            Err(Error::Argument)
        );
        // a stack whose numbers overflow
        let far = translation([1e308, 0.0, 0.0]).unwrap();
        assert_eq!(then(&far, &far), Err(Error::Argument));
    }

    #[test]
    fn distance_along_is_signed_and_ignores_the_sideways_offset() {
        let (o, d) = ([1.0, 2.0, 3.0], [0.0, 1.0, 0.0]);
        assert!((distance_along(o, d, [9.0, 6.0, -4.0]) - 4.0).abs() < 1e-12);
        assert!((distance_along(o, d, [1.0, -1.0, 3.0]) + 3.0).abs() < 1e-12);
        assert_eq!(distance_along(o, d, o), 0.0);
    }

    /// A picture 2:1 on a 40 mm bottom edge is 20 mm high, on the edge's left; a top-left point
    /// stretches it; corners on one line give none.
    #[test]
    fn rect_of_aspect_follows_its_bottom_edge_and_its_shape_or_top_corner() {
        assert_eq!(
            rect_of_aspect([0.0, 0.0], [40.0, 0.0], None, 0.5),
            Some([[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], [0.0, 20.0]])
        );
        assert_eq!(
            rect_of_aspect([0.0, 0.0], [40.0, 0.0], Some([0.0, 30.0]), 0.5),
            Some([[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]])
        );
        assert_eq!(rect_of_aspect([0.0, 0.0], [0.0, 0.0], None, 0.5), None);
        assert_eq!(
            rect_of_aspect([0.0, 0.0], [40.0, 0.0], Some([20.0, 0.0]), 0.5),
            None
        );
        assert_eq!(
            rect_of_aspect([f64::NAN, 0.0], [40.0, 0.0], None, 0.5),
            None
        );
    }

    /// A 2:1 picture on a 40 mm edge in the XZ plane fits a frame 20 mm high, and one 30 mm high
    /// stretches it; a top-left corner on the bottom edge's line gives no frame.
    #[test]
    fn fit_aspect_fits_a_frame_of_its_shape_and_a_taller_one_stretches_it() {
        let (bl, br) = ([0.0, 0.0, 0.0], [40.0, 0.0, 0.0]);
        assert_eq!(
            fit_aspect(bl, br, [0.0, 0.0, 20.0], 0.5),
            Some((40.0, false))
        );
        assert_eq!(
            fit_aspect(bl, br, [0.0, 0.0, 30.0], 0.5),
            Some((40.0, true))
        );
        assert_eq!(fit_aspect(bl, br, [20.0, 0.0, 0.0], 0.5), None);
    }

    /// A 10 mm square at z = 5 lifted 0.2 mm: the front 0.2 mm above, the back 0.2 mm below.
    #[test]
    fn an_offset_quad_lies_either_side_of_its_plane() {
        let square = [
            [0.0, 0.0, 5.0],
            [10.0, 0.0, 5.0],
            [10.0, 10.0, 5.0],
            [0.0, 10.0, 5.0],
        ];
        let (n, front, back) = offset_quad(square, 0.2).unwrap();
        assert_eq!(n, [0.0, 0.0, 1.0]);
        assert!(front
            .iter()
            .zip(square)
            .all(|(f, s)| near(*f, [s[0], s[1], 5.2], 1e-12)));
        assert!(back
            .iter()
            .zip(square)
            .all(|(b, s)| near(*b, [s[0], s[1], 4.8], 1e-12)));
        assert_eq!(offset_quad([[1.0, 1.0, 1.0]; 4], 0.2), None);
        assert_eq!(offset_quad(square, f64::NAN), None);
        assert_eq!(
            parallelogram_point([1.0, 0.0, 0.0], [4.0, 0.0, 0.0], [0.0, 2.0, 0.0], 0.5, 0.25),
            [3.0, 0.5, 0.0]
        );
        let moved = translation([1.0, 2.0, 3.0]).unwrap();
        assert_eq!(apply_point(&moved, [1.0, 1.0, 1.0]), [2.0, 3.0, 4.0]);
    }

    #[test]
    fn span_along_takes_the_box_corners_either_way_round_and_refuses_what_is_not_finite() {
        let (o, d) = ([1.0, 1.0, 1.0], [1.0, 2.0, 2.0]);
        assert_eq!(
            span_along([-1.0, 0.0, 2.0], [3.0, 5.0, 4.0], o, d),
            Ok([-2.0, 16.0])
        );
        assert_eq!(
            span_along([3.0, 5.0, 4.0], [-1.0, 0.0, 2.0], o, d),
            Ok([-2.0, 16.0])
        );
        assert_eq!(
            span_along([0.0; 3], [1.0; 3], o, [0.0, f64::NAN, 1.0]),
            Err(Error::Argument)
        );
        assert_eq!(
            span_along([0.0; 3], [f64::INFINITY; 3], o, d),
            Err(Error::Argument)
        );
        assert_eq!(
            span_along([0.0; 3], [f64::MAX; 3], o, d),
            Err(Error::Argument)
        );
    }

    /// An axis comes out unit and pointing its largest component positive, whichever way it
    /// was given; a direction too short or not finite has none.
    #[test]
    fn unit_axis_direction_is_unit_and_oriented() {
        assert_eq!(
            unit_axis_direction([0.0, -2.0, 0.0], 1e-9),
            Some([0.0, 1.0, 0.0])
        );
        assert_eq!(
            unit_axis_direction([0.0, 0.0, 4.0], 1e-9),
            Some([0.0, 0.0, 1.0])
        );
        let d = unit_axis_direction([-3.0, 4.0, 0.0], 1e-9).unwrap_or([0.0; 3]);
        assert!(near(d, [-0.6, 0.8, 0.0], 1e-15), "{d:?}");
        assert_eq!(unit_axis_direction([0.0; 3], 1e-9), None);
        assert_eq!(unit_axis_direction([1e-10, 0.0, 0.0], 1e-9), None);
        assert_eq!(unit_axis_direction([f64::NAN, 1.0, 0.0], 1e-9), None);
        assert_eq!(unit_axis_direction([f64::INFINITY, 0.0, 0.0], 1e-9), None);
    }

    #[test]
    fn ray_meets_box_handles_hits_misses_and_non_finite_inputs() {
        let (min, max) = ([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
        assert!(ray_meets_box(
            min,
            max,
            [5.0, 5.0, 50.0],
            [0.0, 0.0, -1.0],
            1e-6
        ));
        assert!(ray_meets_box(
            min,
            max,
            [5.0, 5.0, 5.0],
            [1.0, 0.0, 0.0],
            1e-6
        ));
        assert!(!ray_meets_box(
            min,
            max,
            [5.0, 5.0, 50.0],
            [0.0, 0.0, 1.0],
            1e-6
        ));
        assert!(!ray_meets_box(
            min,
            max,
            [25.0, 5.0, 50.0],
            [0.0, 0.0, -1.0],
            1e-6
        ));
        let nan_min = [f64::NAN, 0.0, 0.0];
        assert!(ray_meets_box(
            nan_min,
            max,
            [5.0, 5.0, 50.0],
            [0.0, 0.0, -1.0],
            1e-6
        ));
    }

    /// The entry is the kernel's: the distance to the padded box (pad 1e-4 here), 0 from
    /// inside, `None` where the ray misses, conservative on non-finite inputs.
    #[test]
    fn ray_box_entry_is_the_distance_to_the_padded_box() {
        let (min, max) = ([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
        let entry = ray_box_entry(min, max, [5.0, 5.0, 50.0], [0.0, 0.0, -3.0], 1e-6);
        assert!(
            entry.is_some_and(|t| (t - (40.0 - 1e-4)).abs() < 1e-9),
            "{entry:?}"
        );
        assert_eq!(
            ray_box_entry(min, max, [5.0, 5.0, 5.0], [1.0, 0.0, 0.0], 1e-6),
            Some(0.0)
        );
        assert_eq!(
            ray_box_entry(min, max, [5.0, 5.0, 50.0], [0.0, 0.0, 1.0], 1e-6),
            None
        );
        assert_eq!(
            ray_box_entry(min, max, [25.0, 5.0, 50.0], [0.0, 0.0, -1.0], 1e-6),
            None
        );
        assert_eq!(
            ray_box_entry(
                [f64::NAN, 0.0, 0.0],
                max,
                [5.0, 5.0, 50.0],
                [0.0, 0.0, -1.0],
                1e-6
            ),
            Some(0.0)
        );
    }

    /// The box test is the kernel's ([`Extent3d::may_reach_point`], tested there), on the box
    /// and point as given (#29324).
    #[test]
    fn point_may_reach_box_forwards_to_the_kernel() {
        let (min, max) = ([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
        assert!(point_may_reach_box(min, max, [11.0, 5.0, 5.0], 1.0));
        assert!(!point_may_reach_box(min, max, [11.1, 5.0, 5.0], 1.0));
        assert!(!point_may_reach_box(min, max, [5.0, 5.0, -2.0], 1.0));
        assert!(point_may_reach_box(min, max, [f64::NAN, 5.0, 5.0], 1.0));
    }
}
