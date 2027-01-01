//! Bead rows broken into lengths (W89, AlexanderMech, 21 Dec 2026: "both"): every row in the same
//! lengths, measured from its face's end, cut out of the rows as they are built. The layers below
//! the rows stay whole.

use cad_values::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_geom::PlaneGeom;
use solidcraft_kernel::{Body, BoolOp, affine, points};

use super::{Result, SurfacingRefusal, bad};
use crate::weld_fillet::{FilletNotice, Row, on_over_start, row_round};

/// How the bead rows of one picked face, or of one contour, run: what the Weld panel counts lengths
/// along.
#[derive(Debug, Clone, PartialEq)]
pub struct RowRead {
    /// The longest row, in millimetres; round a face, its widest ring on the face picked.
    pub length: f64,
    /// The rows are closed rings.
    pub closed: bool,
    /// What laying the lengths along the longest row said.
    pub told: Vec<FilletNotice>,
}

/// `row`'s lengths along rows `length` long, as fractions of it, without the ones left out: one
/// whole length where no row is asked. Round a `closed` row one that runs on over its start ends past 1.
pub(super) fn placed(row: Option<&Row>, length: f64, closed: bool) -> Result<(Vec<[f64; 2]>, RowRead)> {
    let mut told = Vec::new();
    let spans = match row {
        Some(row) => {
            let mut laid = row_round(row, length, closed, 1, &mut told)?;
            if closed {
                on_over_start(row, length, 1, &mut laid, &mut told);
            }
            laid.iter().filter(|l| !l.skip).map(|l| l.span).collect()
        }
        None => vec![[0.0, 1.0]],
    };
    Ok((spans, RowRead { length, closed, told }))
}

/// The straight rows `beads` over the smooth layer `on`, along the unit direction `a`, cut to `row`'s
/// lengths by planes square to them: every row starts level with the layer's end.
pub(super) fn straight(beads: Body, on: &Body, o: [f64; 3], a: [f64; 3], row: Option<&Row>) -> Result<(Body, RowRead)> {
    const X: [f64; 3] = [1.0, 0.0, 0.0];
    let corners = |body: &Body| -> Result<[[f64; 3]; 2]> {
        let b = body.exact_bounds()?;
        Ok([[b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z]])
    };
    // (its box holds a layer turned from the model's axes too loosely: turned so that `a` is x)
    let Some((axis, angle)) = affine::turn_between(a, X) else { return bad("bead rows with no direction") };
    let [min, max] = corners(&solidcraft_kernel::transform_matrix(on, affine::rotation(o, axis, angle)?)?)?;
    let [lo, hi] = affine::span_along(min, max, o, X)?;
    let length = hi - lo;
    let (spans, read) = placed(row, length, false)?;
    let [min, max] = corners(on)?;
    let (Some(centre), Ok(across)) = (points::point_bounds_center([min, max]), points::point_distance(min, max)) else {
        return bad("a surfacing layer with no size");
    };
    let wide = across.value;
    // what lies between the lengths, and past the first and the last one
    let mut gaps = Vec::new();
    let mut end = Some(lo - wide);
    for &[s, e] in &spans {
        if let Some(from) = end.filter(|_| s > 0.0) {
            gaps.push([from, lo + s * length]);
        }
        end = (e < 1.0).then_some(lo + e * length);
    }
    gaps.extend(end.map(|from| [from, hi + wide]));
    if gaps.is_empty() {
        return Ok((beads, read));
    }
    let plane = Plane::from_normal(Vec3::from(centre), Vec3::from(a)).ok_or(SurfacingRefusal::Invalid("bead rows with no direction"))?;
    let square = Region2 {
        outer: Loop2::polygon(&[Vec2::new(-wide, -wide), Vec2::new(wide, -wide), Vec2::new(wide, wide), Vec2::new(-wide, wide)]),
        holes: Vec::new(),
    };
    let off = affine::distance_along(o, a, centre);
    let mut tools = Vec::new();
    for [from, to] in gaps {
        tools.push(solidcraft_kernel::extrude_planar_regions(&plane, std::slice::from_ref(&square), from - off, to - off)?);
    }
    let kept = solidcraft_kernel::boolean(&beads, &joined(tools)?, BoolOp::Cut)?;
    Ok((kept.ok_or(SurfacingRefusal::Invalid("bead rows left empty"))?, read))
}

/// `pieces`, apart from each other, as one body.
pub(super) fn joined(pieces: Vec<Body>) -> Result<Body> {
    match &pieces[..] {
        [] => bad("bead rows left empty"),
        [one] => Ok(one.clone()),
        _ => Ok(solidcraft_kernel::union_all(&pieces.iter().collect::<Vec<_>>())?),
    }
}
