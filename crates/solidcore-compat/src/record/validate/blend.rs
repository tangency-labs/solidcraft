// Written for solidcorex. Apache-2.0.
//! The structure of a blend definition: degrees, counts, knots, finite numbers, the chamfer
//! rules and the nesting of blends in blends (at most 3). What the numbers mean is the rebuild's.

use core::fmt;

use super::StructureCause as C;
use crate::record::blend::{
    BlendDefinition, BlendDefinitionRecord, BlendOffsetRecord, ChamferKindRecord, ChamferRecord,
    ChamferSizeRecord, ExactClassRecord, ExactRoundDefinition, NurbsCurveRecord,
    NurbsSurfaceRecord, OffsetDefinitionRecord, PlaneSupportRecord, ProceduralBlendRecord,
    RadiusRecord, RevolutionRecord, SupportRecord,
};

/// How deep blends nest in blends, the outermost one counted.
pub const MAX_BLEND_DEPTH: u32 = 3;

/// Why a blend definition is not well formed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum BlendWhy {
    /// A curve's dimension is not 2, or is 3 with points that are not 3D.
    CurveDimension,
    /// A curve's degree is under 1 or it has no more points than its degree.
    CurveDegree,
    /// A curve's knots are not points + degree + 1.
    CurveKnotCount,
    /// A rational curve's weights are not one finite number per point.
    CurveWeights,
    /// A curve's numbers are not finite.
    CurveNumbers,
    /// A surface's degrees are under 1 or it has no more points than its degree each way.
    SurfaceDegree,
    /// A surface's points are not `u_count * v_count`.
    SurfaceCount,
    /// A surface's knots are not count + degree + 1 each way.
    SurfaceKnotCount,
    /// A rational surface's weights are not one finite number per point.
    SurfaceWeights,
    /// A surface's numbers are not finite.
    SurfaceNumbers,
    /// A cone or cylinder support's numbers are not finite.
    SupportNumbers,
    /// A plane support's numbers are not finite, or a scale is zero.
    PlaneSupport,
    /// Blends nest past [`MAX_BLEND_DEPTH`].
    TooDeep,
    /// A definition's numbers are not finite.
    DefinitionNumbers,
    /// A chamfer of setbacks has a size not positive, a wedge, or a distance and an angle.
    Setbacks,
    /// A chamfer of setbacks is the only one whose radius is the edge, with order 0.
    SetbackRadius,
    /// A local wedge needs a chamfer of two positive setbacks, of order 0.
    LocalWedge,
    /// An exact round's support is a blend.
    SupportIsBlend,
    /// An exact round's numbers are not finite.
    ExactNumbers,
    /// A leader's map has no scale.
    SingularMap,
    /// A chord keeps its chamfer's sizes.
    ChordSizes,
    /// A chord has order 0 and no ball.
    ChordOrder,
    /// An exact round's chamfer is of setbacks.
    ExactSetbacks,
    /// The ball's radius is not positive.
    BallRadius,
    /// A ball's section is order 1 with no chamfer.
    BallOrder,
    /// An offset's distance is zero: it is its base.
    OffsetDistance,
    /// An offset's bound is negative.
    OffsetBound,
    /// An offset's map has no scale in a direction.
    OffsetMap,
}

impl fmt::Display for BlendWhy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::CurveDimension => "a curve's dimension is 2 or 3, with 3D points when 3",
            Self::CurveDegree => "a curve has degree 1 or more and degree + 1 points",
            Self::CurveKnotCount => "a curve has points + degree + 1 knots",
            Self::CurveWeights => "a rational curve has a finite weight per point",
            Self::CurveNumbers => "a curve's numbers are finite",
            Self::SurfaceDegree => "a surface has degree 1 or more and degree + 1 points each way",
            Self::SurfaceCount => "a surface has u_count * v_count points",
            Self::SurfaceKnotCount => "a surface has count + degree + 1 knots each way",
            Self::SurfaceWeights => "a rational surface has a finite weight per point",
            Self::SurfaceNumbers => "a surface's numbers are finite",
            Self::SupportNumbers => "a cone or cylinder's numbers are finite",
            Self::PlaneSupport => "a plane's numbers are finite with non-zero scales",
            Self::TooDeep => "blends nest at most 3 definitions deep",
            Self::DefinitionNumbers => "a definition's numbers are finite",
            Self::Setbacks => {
                "a chamfer of setbacks has positive sizes, no wedge, and no distance-and-angle size"
            }
            Self::SetbackRadius => {
                "a chamfer of setbacks, of order 0, has the edge for its radius, and only it has"
            }
            Self::LocalWedge => {
                "a local wedge needs a chamfer of two positive setbacks, of order 0"
            }
            Self::SupportIsBlend => "an exact round's supports are faces",
            Self::ExactNumbers => "an exact round's numbers are finite",
            Self::SingularMap => "the leader's map has a scale",
            Self::ChordSizes => "a chord keeps its chamfer's sizes",
            Self::ChordOrder => "a chord's section is of order 0, with no ball",
            Self::ExactSetbacks => "an exact round's chamfer is of offsets",
            Self::BallRadius => "the ball's radius is positive",
            Self::BallOrder => "an exact round's section is the ball's circle",
            Self::OffsetDistance => "an offset's distance is not zero",
            Self::OffsetBound => "an offset's bound is not negative",
            Self::OffsetMap => "an offset's map has a scale each way",
        })
    }
}

type R = Result<(), C>;

const fn refuse(field: &'static str, why: BlendWhy) -> C {
    C::Blend { field, why }
}

fn finite(values: &[f64]) -> bool {
    values.iter().all(|v| v.is_finite())
}

fn points_finite(points: &[[f64; 3]]) -> bool {
    points.iter().all(|p| finite(p))
}

fn revolution_finite(r: &RevolutionRecord) -> bool {
    points_finite(&[r.origin, r.x_axis, r.y_axis])
        && r.radius.is_finite()
        && r.semi_angle_deg.is_finite()
}

fn knot_count(count: usize, degree: u32) -> Option<usize> {
    count
        .checked_add(usize::try_from(degree).ok()?)?
        .checked_add(1)
}

fn curve(c: &NurbsCurveRecord, field: &'static str) -> R {
    use BlendWhy as W;
    if !(c.dim == 2 || c.dim == 3) || (c.dim == 3 && !c.points_3d) {
        return Err(refuse(field, W::CurveDimension));
    }
    if c.degree < 1 || c.points.len() <= c.degree as usize {
        return Err(refuse(field, W::CurveDegree));
    }
    if knot_count(c.points.len(), c.degree) != Some(c.knots.len()) {
        return Err(refuse(field, W::CurveKnotCount));
    }
    if let Some(w) = &c.weights
        && (w.len() != c.points.len() || !finite(w))
    {
        return Err(refuse(field, W::CurveWeights));
    }
    if !finite(&c.knots) || !points_finite(&c.points) {
        return Err(refuse(field, W::CurveNumbers));
    }
    Ok(())
}

fn surface(s: &NurbsSurfaceRecord, field: &'static str) -> R {
    use BlendWhy as W;
    let (nu, nv) = (s.u_count as usize, s.v_count as usize);
    if s.u_degree < 1 || s.v_degree < 1 || nu <= s.u_degree as usize || nv <= s.v_degree as usize {
        return Err(refuse(field, W::SurfaceDegree));
    }
    if nu.checked_mul(nv) != Some(s.points.len()) {
        return Err(refuse(field, W::SurfaceCount));
    }
    if knot_count(nu, s.u_degree) != Some(s.u_knots.len())
        || knot_count(nv, s.v_degree) != Some(s.v_knots.len())
    {
        return Err(refuse(field, W::SurfaceKnotCount));
    }
    if let Some(w) = &s.weights
        && (w.len() != s.points.len() || !finite(w))
    {
        return Err(refuse(field, W::SurfaceWeights));
    }
    if !finite(&s.u_knots) || !finite(&s.v_knots) || !points_finite(&s.points) {
        return Err(refuse(field, W::SurfaceNumbers));
    }
    Ok(())
}

fn plane_finite(p: &PlaneSupportRecord) -> bool {
    points_finite(&[p.origin, p.x_axis, p.y_axis])
        && finite(&p.uv_scale)
        && p.uv_scale.iter().all(|&s| s != 0.0)
}

fn support_form(
    form: &NurbsSurfaceRecord,
    revolution: Option<&RevolutionRecord>,
    plane: Option<&PlaneSupportRecord>,
    field: &'static str,
) -> R {
    surface(form, field)?;
    if revolution.is_some_and(|r| !revolution_finite(r)) {
        return Err(refuse(field, BlendWhy::SupportNumbers));
    }
    if plane.is_some_and(|p| !plane_finite(p)) {
        return Err(refuse(field, BlendWhy::PlaneSupport));
    }
    Ok(())
}

fn support(s: &SupportRecord, depth: u32, field: &'static str) -> R {
    match s {
        SupportRecord::Nurbs {
            form,
            revolution,
            plane,
            ..
        } => support_form(form, revolution.as_ref(), plane.as_ref(), field),
        SupportRecord::Blend(b) => nested(b, depth + 1),
    }
}

fn chamfer_sizes(c: &ChamferRecord) -> [f64; 3] {
    match c.size {
        ChamferSizeRecord::Distances([a, b]) => [a, b, c.wedge],
        ChamferSizeRecord::DistanceAngle { distance, angle } => [distance, angle, c.wedge],
        ChamferSizeRecord::Chord(l) => [l, l, c.wedge],
    }
}

fn setbacks_refused(c: &ChamferRecord) -> bool {
    if c.kind != ChamferKindRecord::Setbacks {
        return false;
    }
    let [a, b, _] = chamfer_sizes(c);
    !(a > 0.0 && b > 0.0)
        || c.wedge != 0.0
        || matches!(c.size, ChamferSizeRecord::DistanceAngle { .. })
}

fn definition(d: &BlendDefinitionRecord, depth: u32) -> R {
    use BlendWhy as W;
    if depth > MAX_BLEND_DEPTH {
        return Err(refuse("definition.supports", W::TooDeep));
    }
    for s in &d.supports {
        support(s, depth, "definition.supports")?;
    }
    let numbers = [
        d.sides[0],
        d.sides[1],
        d.thumbweight,
        d.bound,
        d.map.a[0],
        d.map.a[1],
        d.map.b[0],
        d.map.b[1],
    ];
    if !finite(&numbers) {
        return Err(refuse("definition", W::DefinitionNumbers));
    }
    if d.chamfer
        .as_ref()
        .is_some_and(|c| !finite(&chamfer_sizes(c)))
    {
        return Err(refuse("definition.chamfer", W::DefinitionNumbers));
    }
    if d.chamfer.as_ref().is_some_and(setbacks_refused) {
        return Err(refuse("definition.chamfer", W::Setbacks));
    }
    let setbacks = d
        .chamfer
        .is_some_and(|c| c.kind == ChamferKindRecord::Setbacks);
    if setbacks != matches!(d.radius, RadiusRecord::Edge) || (setbacks && d.order != 0) {
        return Err(refuse("definition.radius", W::SetbackRadius));
    }
    match &d.radius {
        RadiusRecord::Constant { offsets } => {
            if !finite(offsets) {
                return Err(refuse("definition.radius", W::DefinitionNumbers));
            }
        }
        RadiusRecord::Law(law) => curve(law, "definition.radius")?,
        RadiusRecord::Edge => {}
        RadiusRecord::EqualSetback => {
            // equal setbacks, or since pin #34313 two that differ (each support's own offset)
            let setbacks = matches!(
                d.chamfer.as_ref().map(|c| (c.size, c.kind)),
                Some((ChamferSizeRecord::Distances([a, b]), ChamferKindRecord::Offsets))
                    if a > 0.0 && b > 0.0
            );
            if d.order != 0 || !setbacks {
                return Err(refuse("definition.radius", W::LocalWedge));
            }
        }
    }
    curve(&d.leader, "definition.leader")?;
    for seed in &d.seeds {
        curve(seed, "definition.seeds")?;
    }
    Ok(())
}

fn nested(b: &ProceduralBlendRecord, depth: u32) -> R {
    definition(&b.definition, depth)?;
    surface(&b.net, "net")
}

fn exact(r: &ExactRoundDefinition) -> R {
    use BlendWhy as W;
    for s in &r.supports {
        match s {
            SupportRecord::Nurbs {
                form,
                revolution,
                plane,
                ..
            } => support_form(form, revolution.as_ref(), plane.as_ref(), "supports")?,
            SupportRecord::Blend(_) => return Err(refuse("supports", W::SupportIsBlend)),
        }
    }
    let i = &r.inputs;
    let numbers = [
        r.radius,
        i.uv[0][0],
        i.uv[0][1],
        i.uv[1][0],
        i.uv[1][1],
        i.offsets[0],
        i.offsets[1],
        i.centre[0],
        i.centre[1],
        i.centre[2],
        i.tol,
        r.leader_map.a,
        r.leader_map.b,
    ];
    if !finite(&numbers) {
        return Err(refuse("inputs", W::ExactNumbers));
    }
    if r.leader_map.b == 0.0 {
        return Err(refuse("leader_map", W::SingularMap));
    }
    if r.class == ExactClassRecord::Chord {
        let Some(c) = &r.chamfer else {
            return Err(refuse("chamfer", W::ChordSizes));
        };
        if r.order != 0 || r.radius != 0.0 {
            return Err(refuse("order", W::ChordOrder));
        }
        if !finite(&chamfer_sizes(c)) {
            return Err(refuse("chamfer", W::ExactNumbers));
        }
        if c.kind == ChamferKindRecord::Setbacks {
            return Err(refuse("chamfer", W::ExactSetbacks));
        }
    } else {
        if r.radius <= 0.0 {
            return Err(refuse("radius", W::BallRadius));
        }
        if r.order != 1 || r.chamfer.is_some() {
            return Err(refuse("order", W::BallOrder));
        }
    }
    if let Some(l) = &r.leader {
        curve(l, "leader")?;
    }
    Ok(())
}

fn offset(d: &OffsetDefinitionRecord) -> R {
    use BlendWhy as W;
    surface(&d.base, "offset.base")?;
    let ([a0, a1], [b0, b1]) = (d.map.a, d.map.b);
    if !finite(&[d.distance, d.bound, a0, a1, b0, b1]) {
        return Err(refuse("offset", W::DefinitionNumbers));
    }
    if d.distance == 0.0 {
        return Err(refuse("offset.distance", W::OffsetDistance));
    }
    if d.bound < 0.0 {
        return Err(refuse("offset.bound", W::OffsetBound));
    }
    if b0 == 0.0 || b1 == 0.0 {
        return Err(refuse("offset.map", W::OffsetMap));
    }
    Ok(())
}

/// An offset of a blend: the blend as a nested one (its supports nested at most
/// [`MAX_BLEND_DEPTH`] deep with it), the distance finite and not zero (the offset by zero is
/// the blend itself), the bound finite and not negative (the pin's
/// `BlendOffsetRecord::validate`).
fn blend_offset(o: &BlendOffsetRecord) -> R {
    use BlendWhy as W;
    nested(&o.blend, 1)?;
    if !o.distance.is_finite() {
        return Err(refuse("blend_offset.distance", W::DefinitionNumbers));
    }
    if o.distance == 0.0 {
        return Err(refuse("blend_offset.distance", W::OffsetDistance));
    }
    if !o.net_bound.is_finite() {
        return Err(refuse("blend_offset.net_bound", W::DefinitionNumbers));
    }
    if o.net_bound < 0.0 {
        return Err(refuse("blend_offset.net_bound", W::OffsetBound));
    }
    Ok(())
}

/// The structure of a blend definition, nested supports included.
pub(super) fn validate(d: &BlendDefinition) -> R {
    match d {
        BlendDefinition::Procedural(p) => definition(p, 1),
        BlendDefinition::ExactRound(r) => exact(r),
        BlendDefinition::Offset(o) => offset(o),
        BlendDefinition::BlendOffset(o) => blend_offset(o),
    }
}

fn curve_items(c: &NurbsCurveRecord) -> usize {
    c.knots
        .len()
        .saturating_add(c.points.len())
        .saturating_add(c.weights.as_ref().map_or(0, Vec::len))
}

fn surface_items(s: &NurbsSurfaceRecord) -> usize {
    s.u_knots
        .len()
        .saturating_add(s.v_knots.len())
        .saturating_add(s.points.len())
        .saturating_add(s.weights.as_ref().map_or(0, Vec::len))
}

fn support_items(s: &SupportRecord) -> usize {
    match s {
        SupportRecord::Nurbs { form, .. } => surface_items(form),
        SupportRecord::Blend(b) => {
            items_of_definition(&b.definition).saturating_add(surface_items(&b.net))
        }
    }
}

fn items_of_definition(d: &BlendDefinitionRecord) -> usize {
    let law = match &d.radius {
        RadiusRecord::Law(l) => curve_items(l),
        _ => 0,
    };
    d.supports
        .iter()
        .map(support_items)
        .chain([law, curve_items(&d.leader)])
        .chain(d.seeds.iter().map(curve_items))
        .fold(0usize, usize::saturating_add)
}

/// How many numbers a validated definition holds, for the item budget.
pub(super) fn items(d: &BlendDefinition) -> usize {
    match d {
        BlendDefinition::Procedural(p) => items_of_definition(p),
        BlendDefinition::ExactRound(r) => r
            .supports
            .iter()
            .map(support_items)
            .chain([r.leader.as_ref().map_or(0, curve_items)])
            .fold(0usize, usize::saturating_add),
        BlendDefinition::Offset(o) => surface_items(&o.base),
        BlendDefinition::BlendOffset(o) => {
            items_of_definition(&o.blend.definition).saturating_add(surface_items(&o.blend.net))
        }
    }
}
