//! What a face is, written beside its net: a round, a chamfer, an offset, a piece of a ball or a
//! screw wall as the model's [`Defined`], and the surfaces and curves it is made from as entities
//! of the model no face or edge lies on.
//!
//! Every number is the record's own. A net keeps its points multiplied by their weights as the
//! record holds them, so the reader has the very net the bound was proved on. A definition the
//! model cannot state in full is not stated: the face is then written on its net alone, with the
//! reason returned here.
//!
//! The parameters and the normal of a [`Defined`] surface are its net's, which are the record
//! face's too, so a support's side, its foot and an offset's distance are copied as they stand.

use solidcore_record::brep::blend::{
    BlendDefinition, BlendDefinitionRecord, ChamferKindRecord, ChamferRecord, ChamferSizeRecord, ExactClassRecord, ExactNetKindRecord,
    ExactRoundDefinition, NurbsCurveRecord, NurbsSurfaceRecord, ParameterMapRecord, ProceduralBlendRecord, RadiusRecord, SupportKindRecord,
    SupportRecord,
};
use solidcore_record::brep::sweep::{SweepDefinition, SweepMotion};
use solidcore_record::brep::{Curve, Surface};
use solidcraft_kernel_api::neutral as model;
use solidcraft_kernel_api::neutral::definition::{
    Against, Asked, AskedSize, BallPatch, Blend, Claim, ClaimBasis, ClassInputs, Defined, ExactClass, Fullness, Offset, RadialLaw, RadiusLaw,
    ScrewWall, Section, Size, SmoothOrder, SpineMap, StandsFor, Stations, Support, SurfaceDefinition, UvMap, half_angles_follow,
};

use super::cross;
use super::prove::{off_ball, off_wall, turned_by};
use super::rebuild::{RECEIVED, wall_tolerance};

/// Why a definition is not stated, in words that end "...not kept: ".
pub(super) type Stated<T> = std::result::Result<T, String>;

/// The thumbweight that means a rule and no weight: at each station the section that takes off the
/// area the ball's circle would (solidcore's `GN_THUMBWEIGHT_EQUAL_AREA`).
pub(super) const EQUAL_AREA: f64 = 2.0;

/// How far apart, of their size, two sizes of a round are one but for rounding.
const SIZE_ROUNDING: f64 = 8.0 * f64::EPSILON;
/// How many times the difference of two such sizes the round is taken to move by. An estimate: the
/// section moves by the difference over the sine of the wedge, and no wedge is measured here.
const SIZE_REACH: f64 = 1e4;
/// How far a net may run past the range of a curve its definition is stated by, of that range, and
/// end at its end.
pub(super) const SAME_END: f64 = 1e-9;

/// A definition written, with the entities it is made from.
#[derive(Default)]
pub(super) struct Made {
    pub(super) surfaces: Vec<model::Surface>,
    pub(super) curves: Vec<model::Curve>,
    /// What of it the model has no place for, though the rest is stated.
    pub(super) lost: Option<String>,
}

impl Made {
    fn surface(&mut self, id: String, carrier: model::SurfaceCarrier) -> String {
        self.surfaces.push(model::Surface { id: id.clone(), carrier });
        id
    }

    fn curve(&mut self, id: String, carrier: model::CurveCarrier) -> String {
        self.curves.push(model::Curve { id: id.clone(), carrier });
        id
    }
}

/// What `surface`, a record face's held by its definition, is, beside `net`, its NURBS. The
/// entities it is made from are named after `id`. `unproved`: the kernel built it without proving
/// its net.
pub(super) fn defined(id: &str, surface: &Surface, record_net: &Surface, unproved: bool, made: &mut Made) -> Stated<Defined> {
    let (net, weighted) = face_net(record_net)?;
    let mut basis = if unproved { ClaimBasis::Estimated } else { ClaimBasis::Proved };
    // The definition, its map, the bound and what the bound is to.
    let (definition, map, bound, against) = match surface {
        Surface::Blend { definition } => match definition.as_ref() {
            BlendDefinition::Procedural(d) => {
                let (bound, as_built) = stated_bound(d);
                if !as_built {
                    basis = ClaimBasis::Estimated;
                }
                (SurfaceDefinition::Blend(Box::new(blend(id, d, made)?)), Some(uv_map(&d.map)), bound, Against::Definition)
            }
            // Its net is its definition, and nothing is said of its parameters but along the spine.
            BlendDefinition::ExactRound(d) => (SurfaceDefinition::Blend(Box::new(exact(id, d, made)?)), None, 0.0, Against::Definition),
            // Its base is a bare net, so that net is the surface moved.
            BlendDefinition::Offset(o) => {
                let base = made.surface(format!("{id}.base"), net_carrier(&o.base));
                (SurfaceDefinition::Offset(Offset { base, distance: o.distance }), Some(uv_map(&o.map)), o.bound, Against::Definition)
            }
            // Its base is a round's definition; its bound is to the round's net moved.
            BlendDefinition::BlendOffset(o) => {
                let base = nested(format!("{id}.base"), &o.blend, made)?;
                let same = UvMap { offset: [0.0; 2], scale: [1.0; 2], swapped: false };
                (SurfaceDefinition::Offset(Offset { base, distance: o.distance }), Some(same), o.net_bound, Against::BaseNet)
            }
        },
        Surface::Sweep { definition } => {
            let (wall, map) = screw(id, definition, &net, made)?;
            let (bound, proved) = wall_bound(definition, record_net)?;
            // The record does not say who proved its bound, so it is proved here or not claimed.
            basis = if proved { ClaimBasis::Proved } else { ClaimBasis::Estimated };
            (SurfaceDefinition::ScrewWall(Box::new(wall)), Some(map), bound, Against::Definition)
        }
        Surface::BallPatch { center, radius } => {
            let bound = off_ball(record_net, *center, *radius).ok_or_else(|| "its net is not on the ball it states".to_owned())?;
            // No reader of ours takes one wider, so none is stated.
            if !(bound <= RECEIVED) {
                return Err(format!("its net is only proved to be within {bound} mm of the ball it states, and {RECEIVED} is the most taken"));
            }
            basis = ClaimBasis::Proved;
            (SurfaceDefinition::BallPatch(BallPatch { centre: *center, radius: *radius }), None, bound, Against::Definition)
        }
        _ => return Err("it has no definition".into()),
    };
    let claim = Claim { bound: Some(bound), basis, against, aim: None };
    Ok(Defined { net, weighted, definition, source: None, placement: None, map, claim })
}

fn degree(knots: &[f64], points: usize) -> Stated<u32> {
    knots.len().checked_sub(points + 1).and_then(|d| u32::try_from(d).ok()).ok_or_else(|| "its spline's knots do not fit its points".into())
}

/// A face's net as the record holds it, and whether its points are multiplied by their weights.
fn face_net(s: &Surface) -> Stated<(model::NurbsSurface, bool)> {
    let of = |u_knots: &[f64], v_knots: &[f64], points: Vec<Vec<[f64; 3]>>, weights| -> Stated<model::NurbsSurface> {
        Ok(model::NurbsSurface {
            u_degree: degree(u_knots, points.len())?,
            v_degree: degree(v_knots, points.first().map_or(0, Vec::len))?,
            u_knots: u_knots.to_vec(),
            v_knots: v_knots.to_vec(),
            points,
            weights,
            u_periodic: false,
            v_periodic: false,
        })
    };
    match s {
        Surface::Spline { u_knots, v_knots, points } => Ok((of(u_knots, v_knots, points.clone(), None)?, false)),
        Surface::RationalSpline { u_knots, v_knots, homogeneous } => {
            let points = homogeneous.iter().map(|row| row.iter().map(|h| [h[0], h[1], h[2]]).collect()).collect();
            let weights = homogeneous.iter().map(|row| row.iter().map(|h| h[3]).collect()).collect();
            Ok((of(u_knots, v_knots, points, Some(weights))?, true))
        }
        _ => Err("its net is no spline".into()),
    }
}

fn net_surface(n: &NurbsSurfaceRecord) -> (model::NurbsSurface, bool) {
    let row = (n.v_count as usize).max(1);
    let net = model::NurbsSurface {
        u_degree: n.u_degree,
        v_degree: n.v_degree,
        u_knots: n.u_knots.clone(),
        v_knots: n.v_knots.clone(),
        points: n.points.chunks(row).map(<[_]>::to_vec).collect(),
        weights: n.weights.as_ref().map(|w| w.chunks(row).map(<[_]>::to_vec).collect()),
        u_periodic: false,
        v_periodic: false,
    };
    (net, n.weights.is_some())
}

/// A net a definition is made from, bare.
fn net_carrier(n: &NurbsSurfaceRecord) -> model::SurfaceCarrier {
    match net_surface(n) {
        (net, true) => model::SurfaceCarrier::NurbsWeighted(net),
        (net, false) => model::SurfaceCarrier::Nurbs(net),
    }
}

fn space_curve(c: &NurbsCurveRecord) -> Stated<model::CurveCarrier> {
    if c.dim != 3 {
        return Err("its spine is not a curve in space".into());
    }
    let curve = model::NurbsCurve { degree: c.degree, knots: c.knots.clone(), points: c.points.clone(), weights: c.weights.clone(), periodic: false };
    Ok(if c.weights.is_some() { model::CurveCarrier::NurbsWeighted(curve) } else { model::CurveCarrier::Nurbs(curve) })
}

/// A foot: where on its support the section ends, over the spine's parameter.
fn foot(c: &NurbsCurveRecord) -> model::Pcurve {
    let points = c.points.iter().map(|p| [p[0], p[1]]).collect();
    let curve = model::NurbsPcurve { degree: c.degree, knots: c.knots.clone(), points, weights: c.weights.clone() };
    if c.weights.is_some() { model::Pcurve::NurbsWeighted(curve) } else { model::Pcurve::Nurbs(curve) }
}

fn uv_map(m: &ParameterMapRecord) -> UvMap {
    UvMap { offset: m.a, scale: m.b, swapped: m.swapped }
}

/// A round a definition is made from: its own definition and net. The proof of the outer face
/// takes this one as it is stated and says nothing of its net, and the record does not say whether
/// anything did, so its bound is an estimate.
fn nested(id: String, b: &ProceduralBlendRecord, made: &mut Made) -> Stated<String> {
    let blend = blend(&id, &b.definition, made)?;
    let (net, weighted) = net_surface(&b.net);
    let (bound, _) = stated_bound(&b.definition);
    let defined = Defined {
        net,
        weighted,
        definition: SurfaceDefinition::Blend(Box::new(blend)),
        source: None,
        placement: None,
        map: Some(uv_map(&b.definition.map)),
        claim: Claim { bound: Some(bound), basis: ClaimBasis::Estimated, against: Against::Definition, aim: None },
    };
    Ok(made.surface(id, model::SurfaceCarrier::Defined(Box::new(defined))))
}

/// The surface a section stands on, and the analytic one it is a net of where the record says so.
fn support(id: String, s: &SupportRecord, made: &mut Made) -> Stated<Support> {
    let of = |surface, stated_kind, stands_for| Support { surface, side: None, foot: None, stated_kind, stands_for };
    let (kind, form, revolution, plane) = match s {
        SupportRecord::Blend(b) => return Ok(of(nested(id, b, made)?, None, None)),
        SupportRecord::Nurbs { kind, form, revolution, plane } => (*kind, form, revolution, plane),
    };
    let analytic = if let Some(r) = revolution {
        let frame = model::Frame { origin: r.origin, axis: cross(r.x_axis, r.y_axis), x: r.x_axis };
        let carrier = if kind == SupportKindRecord::Cylinder {
            model::SurfaceCarrier::Cylinder { frame, radius: r.radius }
        } else {
            model::SurfaceCarrier::Cone { frame, radius: r.radius, half_angle: r.semi_angle_deg.to_radians() }
        };
        Some((carrier, None))
    } else {
        plane.as_ref().map(|p| {
            let frame = model::Frame { origin: p.origin, axis: cross(p.x_axis, p.y_axis), x: p.x_axis };
            (model::SurfaceCarrier::Plane { frame }, Some(UvMap { offset: [0.0; 2], scale: p.uv_scale, swapped: false }))
        })
    };
    let stands_for = analytic.map(|(carrier, map)| StandsFor { surface: made.surface(format!("{id}.is"), carrier), over: None, within: None, map });
    let name = kind_name(kind).map(str::to_owned);
    Ok(of(made.surface(id, net_carrier(form)), name, stands_for))
}

/// The model's word for a support's analytic kind.
pub(super) fn kind_name(kind: SupportKindRecord) -> Option<&'static str> {
    match kind {
        SupportKindRecord::Free => None,
        SupportKindRecord::Plane => Some("plane"),
        SupportKindRecord::Cylinder => Some("cylinder"),
        SupportKindRecord::Cone => Some("cone"),
        SupportKindRecord::Sphere => Some("sphere"),
        SupportKindRecord::Torus => Some("torus"),
    }
}

pub(super) fn class_name(class: ExactClassRecord) -> &'static str {
    match class {
        ExactClassRecord::Line => "line",
        ExactClassRecord::Circle => "circle",
        ExactClassRecord::Point => "point",
        ExactClassRecord::Chord => "chord",
        ExactClassRecord::Conic => "conic",
        ExactClassRecord::ConicPair => "conic_pair",
        ExactClassRecord::NodalQuartic => "nodal_quartic",
    }
}

pub(super) fn net_kind_name(kind: ExactNetKindRecord) -> &'static str {
    match kind {
        ExactNetKindRecord::Plane => "plane",
        ExactNetKindRecord::Cylinder => "cylinder",
        ExactNetKindRecord::Cone => "cone",
        ExactNetKindRecord::Sphere => "sphere",
        ExactNetKindRecord::Torus => "torus",
        ExactNetKindRecord::Revolution => "revolution",
        ExactNetKindRecord::BallPatch => "ball_patch",
        ExactNetKindRecord::BSpline => "nurbs",
    }
}

fn asked(c: &ChamferRecord) -> Stated<Asked> {
    if c.kind != ChamferKindRecord::Offsets {
        return Err("a chamfer whose setbacks are held from the edge".into());
    }
    let size = match c.size {
        ChamferSizeRecord::Distances(d) => AskedSize::Setbacks(d),
        ChamferSizeRecord::DistanceAngle { distance, angle } => AskedSize::DistanceAngle { distance, angle },
        ChamferSizeRecord::Chord(c) => AskedSize::Chord(c),
    };
    Ok(Asked { size, wedge: c.wedge })
}

/// `b` where its sizes, section and class go together as the model has them.
fn stands(b: Blend) -> Stated<Blend> {
    if !b.is_a_kind() {
        return Err("its section and its size are no pair the model has".into());
    }
    if let Some(c) = b.contradiction() {
        return Err(format!("its sizes disagree: {c:?}"));
    }
    Ok(b)
}

/// Whether the two sizes of a round are one: the kernel works each out from the round's own
/// size, and they come out apart by rounding.
fn one_size(a: f64, b: f64) -> bool {
    (a - b).abs() <= SIZE_ROUNDING * a.abs().max(b.abs())
}

/// How far a round's net is from the definition stated, and whether that is the record's own bound.
/// Where the round's two sizes are stated as one it is not: what that moves the round by is added
/// as an estimate, and the claim is an estimate with it.
fn stated_bound(d: &BlendDefinitionRecord) -> (f64, bool) {
    match &d.radius {
        RadiusRecord::Constant { offsets: [a, b] } if d.order != 0 && a != b => (d.bound + SIZE_REACH * (a - b).abs(), false),
        _ => (d.bound, true),
    }
}

/// A rolling ball's round or chamfer.
fn blend(id: &str, d: &BlendDefinitionRecord, made: &mut Made) -> Stated<Blend> {
    let side = |s: f64| match s {
        1.0 => Ok(Some(model::Sense::Forward)),
        -1.0 => Ok(Some(model::Sense::Reversed)),
        _ => Err(format!("a support's side is {s}")),
    };
    let section = match d.order {
        0 => Section::Chord,
        1 => Section::Circle,
        n => {
            let order = match n {
                2 => SmoothOrder::G2,
                3 => SmoothOrder::G3,
                4 => SmoothOrder::G4,
                _ => return Err(format!("its section is of order {n}")),
            };
            let fullness = match d.thumbweight {
                EQUAL_AREA => Fullness::EqualArea,
                w if w.is_finite() && w < 1.0 => Fullness::Weight(w),
                w => return Err(format!("its section's weight is {w}")),
            };
            Section::Smooth { order, fullness }
        }
    };
    let size = match &d.radius {
        RadiusRecord::Constant { offsets } if d.order == 0 => Size::Offsets(*offsets),
        RadiusRecord::Constant { offsets: [a, b] } if one_size(*a, *b) => Size::Constant(a.max(*b)),
        RadiusRecord::Constant { offsets: [a, b] } => return Err(format!("its ball stands {a} off one support and {b} off the other")),
        RadiusRecord::Law(law) => Size::Law(RadiusLaw {
            // The kernel's varying round is the envelope of its balls (solidcore's
            // docs/generic-blend.md, 2.2), never their great circles. The ball at the spine's
            // parameter t has the law's value at that same t, whatever the law's shape and not by
            // length, so the law and the leader both go with their parameters as stored.
            stations: Stations::RollingBall,
            degree: law.degree,
            knots: law.knots.clone(),
            values: law.points.iter().map(|p| p[0]).collect(),
            weights: law.weights.clone(),
            weighted: law.weights.is_some(),
        }),
        RadiusRecord::EqualSetback => match d.chamfer.map(|c| c.size) {
            Some(ChamferSizeRecord::Distances(setbacks)) => Size::Setbacks(setbacks),
            _ => return Err("a chamfer held by its setbacks that has none".into()),
        },
        RadiusRecord::Edge => return Err("a chamfer whose setbacks are held from the edge".into()),
    };
    let mut supports = [support(format!("{id}.0"), &d.supports[0], made)?, support(format!("{id}.1"), &d.supports[1], made)?];
    for ((s, at), seed) in supports.iter_mut().zip(d.sides).zip(&d.seeds) {
        s.side = side(at)?;
        s.foot = Some(foot(seed));
    }
    let spine = Some(made.curve(format!("{id}.spine"), space_curve(&d.leader)?));
    stands(Blend { supports, spine, size, section, asked: d.chamfer.as_ref().map(asked).transpose()?, exact: None })
}

/// A round whose net is its definition: a ball between two faces, or a chamfer between planes.
fn exact(id: &str, d: &ExactRoundDefinition, made: &mut Made) -> Stated<Blend> {
    let i = &d.inputs;
    let chord = d.class == ExactClassRecord::Chord;
    let mut supports = [support(format!("{id}.0"), &d.supports[0], made)?, support(format!("{id}.1"), &d.supports[1], made)?];
    if !chord {
        // The ball is on the side of each support its centre is.
        for (s, offset) in supports.iter_mut().zip(i.offsets) {
            s.side = Some(if offset < 0.0 { model::Sense::Reversed } else { model::Sense::Forward });
        }
    }
    let spine = d.leader.as_ref().map(|l| Ok::<_, String>(made.curve(format!("{id}.spine"), space_curve(l)?))).transpose()?;
    let class = ExactClass {
        class: class_name(d.class).into(),
        net_kind: Some(net_kind_name(d.net_kind).into()),
        along: Some(SpineMap { offset: d.leader_map.a, scale: d.leader_map.b, along_v: d.leader_map.along_v }),
        inputs: Some(ClassInputs {
            uv: i.uv,
            offsets: i.offsets,
            centre: i.centre,
            within: i.tol,
            ball_on_collapsed: i.ball_on_collapsed,
            radii_can_change: i.radii_can_change,
        }),
    };
    stands(Blend {
        supports,
        spine,
        size: if chord { Size::Offsets(i.offsets) } else { Size::Constant(d.radius) },
        section: if chord { Section::Chord } else { Section::Circle },
        asked: d.chamfer.as_ref().map(asked).transpose()?,
        exact: Some(class),
    })
}

/// The interval a line of parameters runs through the domain of a net's direction, rising.
pub(super) fn run(knots: &[f64], degree: u32, offset: f64, scale: f64) -> Stated<[f64; 2]> {
    let p = degree as usize;
    let ends = (knots.get(p), knots.len().checked_sub(p + 1).and_then(|i| knots.get(i)));
    let (Some(a), Some(b)) = ends else { return Err("its net has no domain".into()) };
    let (a, b) = (offset + scale * a, offset + scale * b);
    Ok(if a <= b { [a, b] } else { [b, a] })
}

/// How far a wall's net is from the wall as the model states it, whose half angles are half its
/// spans' widths, and whether that is proved. The record's own bound is about the half angles the
/// record has: what the change to the others moves the wall by comes on top. The proof is of the
/// whole of the net against the wall as stated; where it cannot be had the record's bound is
/// passed on as an estimate. A net that is proved nowhere near the wall is not stated as one.
fn wall_bound(d: &SweepDefinition, net: &Surface) -> Stated<(f64, bool)> {
    let mut stated = d.clone();
    stated.half_angles = d.stations.windows(2).map(|s| 0.5 * (s[1] - s[0])).collect();
    // The width's own rounding with it.
    let by = stated.half_angles.iter().zip(&d.half_angles).fold(0.0_f64, |m, (to, from)| {
        let by = (to - from).abs();
        m.max(if by > 0.0 { by + f64::EPSILON * to } else { 0.0 })
    });
    let moved = turned_by(d, by).ok_or_else(|| "how far its half angles move it is not finite".to_owned())?;
    let bound = if moved > 0.0 { (d.bound + moved).next_up() } else { d.bound };
    match off_wall(&stated, net) {
        Ok(off) if off > wall_tolerance(d) => Err(format!("its net is up to {off} mm off the wall it states")),
        Ok(off) => Ok((bound.max(off), true)),
        Err(_) => Ok((bound, false)),
    }
}

/// A profile carried by a screw. The record's first parameter is the profile's and its second the
/// turn's; the model's are the turn's, then the profile's, so the map exchanges them.
fn screw(id: &str, d: &SweepDefinition, net: &model::NurbsSurface, made: &mut Made) -> Stated<(ScrewWall, UvMap)> {
    if !half_angles_follow(&d.stations, &d.half_angles) {
        return Err("its spans' half angles are not half their widths".into());
    }
    let (profile, degree) = match &d.profile {
        Curve::Spline { knots, points } => {
            let degree = degree(knots, points.len())?;
            (
                model::CurveCarrier::Nurbs(model::NurbsCurve {
                    degree,
                    knots: knots.clone(),
                    points: points.clone(),
                    weights: None,
                    periodic: false,
                }),
                degree,
            )
        }
        Curve::RationalSpline { knots, homogeneous } => {
            let degree = degree(knots, homogeneous.len())?;
            let points = homogeneous.iter().map(|h| [h[0], h[1], h[2]]).collect();
            let weights = Some(homogeneous.iter().map(|h| h[3]).collect());
            (model::CurveCarrier::NurbsWeighted(model::NurbsCurve { degree, knots: knots.clone(), points, weights, periodic: false }), degree)
        }
        _ => return Err("its profile is no spline".into()),
    };
    let (Curve::Spline { knots, .. } | Curve::RationalSpline { knots, .. }) = &d.profile else {
        return Err("its profile is no spline".into());
    };
    let map = d.map;
    let (across, across_degree) = if map.swapped { (&net.v_knots, net.v_degree) } else { (&net.u_knots, net.u_degree) };
    // The profile's own ends where the net runs to them, but for rounding.
    let whole = run(knots, degree, 0.0, 1.0)?;
    let used = run(across, across_degree, map.a[0], map.b[0])?;
    let near = SAME_END * (whole[1] - whole[0]);
    if used[0] < whole[0] - near || used[1] > whole[1] + near {
        return Err(format!("its net runs over {used:?} of a profile that runs over {whole:?}"));
    }
    let range = [if used[0] <= whole[0] + near { whole[0] } else { used[0] }, if used[1] >= whole[1] - near { whole[1] } else { used[1] }];
    let SweepMotion::Screw { origin, axis, pitch, law } = &d.motion;
    let wall = ScrewWall {
        profile: made.curve(format!("{id}.profile"), profile),
        range,
        origin: *origin,
        axis: *axis,
        pitch: *pitch,
        radial: law.as_ref().map(|l| RadialLaw { direction: l.direction, angles: l.angles.clone(), offsets: l.offsets.clone() }),
        stations: d.stations.clone(),
    };
    if !wall.is_a_wall() {
        return Err("its numbers are not a wall's as the model has one".into());
    }
    if d.normal_offset.is_some() {
        made.lost =
            Some("the line its profile was offset from has no place in the model, and it crossed with the profile fitted to that offset".into());
    }
    Ok((wall, UvMap { offset: [map.a[1], map.a[0]], scale: [map.b[1], map.b[0]], swapped: !map.swapped }))
}
