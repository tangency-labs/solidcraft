//! A round whose net is its definition (#2485): a round of an exact class (the cylinder on
//! a straight spine, the section turned about a common axis, a piece of the ball, the
//! rational surface on a conic spine) keeps its exact surface as its net, and beside it
//! the definition it was built from: the two supports the ball rolls on, the ball's
//! radius, the section (the ball's circle, order 1) and its leader. The net is S, so the
//! stored bound is 0, and it is re-certified by an identity, not a distance: the supports
//! classified again give the same class, and the net's NURBS form lies on that class's
//! surface, derived from the supports alone, to the rounding of checking it
//! ([`crate::surface::implicit::check_exact_net`]): an analytic surface, or for a rational
//! spine the canal surface about the round's centre line, which lies on both supports'
//! offsets.
//!
//! The round stays its kind ([`crate::surface::surface::SurfaceKind`]: a cone, surface of
//! revolution, sphere, ball patch, or the rational classes' B-spline), so every match on
//! that kind still sees it; its definition rides on the surface
//! ([`crate::surface::surface::Surface::procedural_blend`] is the one way to it, for every
//! blend face). The definition is a set's, not a parametrisation's: the net
//! reparametrised, reversed, swapped, trimmed or split is still on S, so those edits carry
//! it; a motion moves it with the net ([`ExactRound::transform`]). A rational class's
//! proof pairs the net's spans with its centre line's through a map ([`LeaderMap`]) that
//! the net's reversals, reparametrisations and swaps carry; a piece or a trim keeps it.
//!
//! A chamfer between planes (#2486) is the same: the chord between the feet of a line spine
//! is the plane through them ([`ExactClass::Chord`]), kept as a `Plane` with the chamfer's
//! sizes beside it, its section the chord (order 0). A chamfer round a circle (#17875) is
//! the chord too: the line between the feet turned about the faces' common axis, a cone
//! (to its apex, where a face's offset collapses onto the axis), a cylinder or an annulus,
//! certified as its own surface a stated distance from the class's
//! ([`ExactRound::recertify`]). The order-0 section may bulge: an arc
//! between the feet at a sagitta (#15129, a weld bead), the circular cylinder through the
//! feet's lines, kept with the sagitta beside the sizes; the chord is the arc of sagitta 0.
//!
//! Not upstream. Deviations: none (no upstream counterpart). No recursion: the supports
//! are kept as surfaces without definitions of their own (a support that is an exact
//! round, as a corner ball's rounds are, keeps its definition on its own face), so they
//! are walked one level.

use crate::blend::fillet_exact::class::{
    arc_section_implicit, circle_chord_implicit, class_surface, classify_supports, BlendSpine,
    ClassInputs, QuadricKind,
};
use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::tol::are_same;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::EFF_ZERO;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::knots::Side;
use crate::surface::implicit::{
    check_exact_net, lies_on, AnalyticSupport, ClassSurface, ExactNetCheck, Implicit, LeaderMap,
};
use crate::surface::procedural_blend::bead::BeadDefinition;
use crate::surface::procedural_blend::chamfer::ChamferDefinition;
use crate::surface::surface::Surface;

const OP_TRANSFORM: &str = "surface::procedural_blend::exact::ExactRound::transform";
const OP_CIRCLE: &str = "surface::procedural_blend::exact::ExactRound::supports_distance";
const OP_CIRCLE_CHORD: &str = "surface::procedural_blend::exact::ExactRound::circle_chord_distance";

/// Not the fork (#17875): the surface a circle-class chamfer's net is by its own form: its
/// cone, cylinder or plane label, or for a revolution of a line the cone the line through
/// its generator's ends turns on about the revolution's axis, the plane square to it for
/// ends at one height (a generator read back from a record may carry more control points;
/// [`lies_on`] then proves the net on that surface or refuses it). `None` for any other net.
///
/// # Errors
///
/// Those of reading the generator's control points.
fn own_chord(net: &Surface) -> Result<Option<Implicit>> {
    use crate::curve::curve::{Curve, CurveKind};
    use crate::surface::surface::SurfaceKind;
    match net.kind() {
        SurfaceKind::Cone(_) | SurfaceKind::Plane(_) => Ok(AnalyticSupport::of(net)
            .as_ref()
            .map(AnalyticSupport::implicit)),
        SurfaceKind::SurfOfRevolution(rev) => {
            let Some(CurveKind::BSpline(line)) = rev.gen_curve().map(Curve::kind) else {
                return Ok(None);
            };
            let (points, _) = line.control_polygon()?;
            let (Some(p0), Some(p1)) = (points.first(), points.last()) else {
                return Ok(None);
            };
            let position = rev.position();
            let (o, axis) = (
                position.origin(),
                position.x_axis().cross(position.y_axis()),
            );
            let Ok(axis) = axis.unitize() else {
                return Ok(None);
            };
            let (h0, h1) = ((*p0 - o).dot(axis), (*p1 - o).dot(axis));
            let rho = |p: Point3, h: f64| (p - o - axis * h).length();
            let (r0, r1) = (rho(*p0, h0), rho(*p1, h1));
            if (h1 - h0).abs() <= EFF_ZERO * (1.0 + r0.max(r1)) {
                return Ok(Some(Implicit::Plane {
                    origin: o + axis * h0,
                    normal: axis,
                }));
            }
            Ok(Some(Implicit::Cone {
                origin: o + axis * h0,
                axis,
                radius: r0,
                tan_angle: (r1 - r0) / (h1 - h0),
            }))
        }
        _ => Ok(None),
    }
}

/// The class offsets follow the support normals. A chamfer's signed offsets instead
/// follow the normals pointing towards the opposite foot. Recover that side from the
/// two offset planes, independent of the requested sizes and of either plane's UV sense.
fn chord_sizes_match(
    k: &Kernel,
    supports: [&Surface; 2],
    chamfer: ChamferDefinition,
    inputs: &ClassInputs,
) -> Result<bool> {
    let [h0, h1] = inputs.offsets;
    let [a, b] = supports;
    let [uv0, uv1] = inputs.uv;
    let n0 = a
        .evaluate_normal(k, uv0, Side::Left, Side::Left)?
        .unitize()?;
    let n1 = b
        .evaluate_normal(k, uv1, Side::Left, Side::Left)?
        .unitize()?;
    // Foot i is centre - h_i * n_i. Subtract the feet in this local frame so a
    // translation of the part does not change the side decision.
    let chord = n0 * h0 - n1 * h1;
    let directed = [
        if chord.dot(n0) >= 0.0 { h0 } else { -h0 },
        if chord.dot(n1) <= 0.0 { h1 } else { -h1 },
    ];
    Ok(chamfer.matches_offsets(chamfer.offsets()?, directed))
}

/// The torus a round of the circle class is: a surface of revolution's, about its
/// placement's axis, of the circle its generating arc is on (the centre of a rational quadratic
/// arc from its first span's control points: the midpoint of the chord pushed away from the
/// middle point by `a^2 / h`, `a` the half chord, `h` the middle point's distance from the
/// chord's midpoint); or a torus label's own. `None` for any other surface.
///
/// # Errors
///
/// Those of reading the arc's control polygon.
fn own_torus(net: &Surface) -> Result<Option<Implicit>> {
    use crate::curve::curve::{Curve, CurveKind};
    use crate::surface::surface::SurfaceKind;
    match net.kind() {
        SurfaceKind::Torus(_) => Ok(AnalyticSupport::of(net)
            .as_ref()
            .map(AnalyticSupport::implicit)),
        SurfaceKind::SurfOfRevolution(rev) => {
            let Some(CurveKind::BSpline(arc)) = rev.gen_curve().map(Curve::kind) else {
                return Ok(None);
            };
            let (points, _) = arc.control_polygon()?;
            let [p0, p1, p2, ..] = points.as_slice() else {
                return Ok(None);
            };
            let mid = (*p0 + *p2) * 0.5;
            let (a, h) = ((*p0 - mid).length(), (mid - *p1).length());
            if h.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
                return Ok(None);
            }
            let centre = mid + (mid - *p1) * (a * a / (h * h));
            let position = rev.position();
            let (o, axis) = (
                position.origin(),
                position.x_axis().cross(position.y_axis()),
            );
            let along = (centre - o).dot(axis);
            let across = (centre - o) - axis * along;
            Ok(Some(Implicit::Torus {
                centre: o + axis * along,
                axis,
                major: across.length(),
                minor: (*p0 - centre).length(),
            }))
        }
        SurfaceKind::BSpline(form) => Ok(net_torus(form)?),
        _ => Ok(None),
    }
}

/// Not upstream: the torus a single biquadratic rational patch is when one of its directions is
/// a circle's arc (its section) and the other that section turned about an axis (as solidcore's
/// closed-form chain rounds hold their tori, `blend::exact_round::chain`): the section's circle
/// read from its first row's control points (the arc's middle point where its end tangents
/// cross), the axis from the circle its first control point turns on; tried with the section
/// along u, then along v. Only a candidate: [`lies_on`] proves the net holds it, or refuses.
///
/// # Errors
///
/// `SM_ERR` without NURB data.
fn net_torus(form: &crate::nurbs::b_spline_surface::BSplineSurface) -> Result<Option<Implicit>> {
    use crate::nurbs::math::NOW;
    let (nu, nv, points) = form.control_points()?;
    if nu != 3 || nv != 3 || points.len() != 9 {
        return Ok(None);
    }
    let at = |i: usize, j: usize| -> Option<Vec3> {
        let c = points.get(i * nv + j)?;
        let w = if c.w == NOW { 1.0 } else { c.w };
        (w > 0.0).then(|| Vec3::new(c.x / w, c.y / w, c.z / w))
    };
    // the centre of the arc whose control points are p0, p1 (where its end tangents cross), p2
    let centre = |p0: Vec3, p1: Vec3, p2: Vec3| -> Option<Vec3> {
        let mid = (p0 + p2) * 0.5;
        let (a, h) = ((p0 - mid).length(), (mid - p1).length());
        (h.partial_cmp(&(1e-12 * a)) == Some(core::cmp::Ordering::Greater))
            .then(|| mid + (mid - p1) * (a * a / (h * h)))
    };
    let candidate = |section: [Vec3; 3], turned: [Vec3; 3]| -> Option<Implicit> {
        let c = centre(section[0], section[1], section[2])?;
        let q = centre(turned[0], turned[1], turned[2])?;
        let axis = (turned[0] - q).cross(turned[2] - q);
        let n = axis.length();
        if n.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
            return None;
        }
        let axis = axis * (1.0 / n);
        let on_axis = q + axis * (c - q).dot(axis);
        Some(Implicit::Torus {
            centre: on_axis,
            axis,
            major: (c - on_axis).length(),
            minor: (section[0] - c).length(),
        })
    };
    let along_u = || {
        Some((
            [at(0, 0)?, at(1, 0)?, at(2, 0)?],
            [at(0, 0)?, at(0, 1)?, at(0, 2)?],
        ))
    };
    let along_v = || {
        Some((
            [at(0, 0)?, at(0, 1)?, at(0, 2)?],
            [at(0, 0)?, at(1, 0)?, at(2, 0)?],
        ))
    };
    for rows in [along_u(), along_v()].into_iter().flatten() {
        let torus = candidate(rows.0, rows.1);
        if let Some(torus) = torus {
            if lies_on(form, &torus)? {
                return Ok(Some(torus));
            }
        }
    }
    Ok(None)
}

/// Not upstream (#10876): the torus `net` is when it is a round of the circle class kept as
/// its definition ([`ExactClass::Circle`], whose net is re-certified on that torus by an
/// identity), as its centre, unit axis, and major and minor radii; `None` for any other
/// surface.
///
/// # Errors
///
/// Those of reading the arc's control polygon.
pub fn circle_round_torus(net: &Surface) -> Result<Option<(Point3, Vec3, f64, f64)>> {
    let circle = matches!(
        net.procedural_blend(),
        Some(crate::surface::procedural_blend::BlendRef::Exact { round, .. })
            if round.class() == ExactClass::Circle
    );
    if !circle {
        return Ok(None);
    }
    Ok(match own_torus(net)? {
        Some(Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        }) => Some((centre, axis, major, minor)),
        _ => None,
    })
}

/// Not upstream (#10876): the torus a surface of revolution of a circular arc (or a torus) is,
/// read off its generating arc's control polygon as the circle class's own check reads it,
/// as its centre, unit axis, and major and minor radii; `None` for any other surface. A
/// reading, not a certificate: the caller proves what it relies on.
///
/// # Errors
///
/// Those of reading the arc's control polygon.
pub fn revolved_circle_torus(net: &Surface) -> Result<Option<(Point3, Vec3, f64, f64)>> {
    Ok(match own_torus(net)? {
        Some(Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        }) => Some((centre, axis, major, minor)),
        _ => None,
    })
}

/// The exact class of a round whose net is its definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExactClass {
    /// A straight spine: the cylinder of the ball's radius about it.
    Line,
    /// A circle about the supports' common axis: the ball's section turned about it.
    Circle,
    /// One point: a piece of the ball.
    Point,
    /// A chamfer (order 0): between planes (#2486) the chord between the feet of the line
    /// its offsets meet in, the plane through them; round a circle (#17875) the chord
    /// between the feet of the circle its offsets meet in, turned about the faces' axis.
    Chord,
    /// A plane section of a cylinder or cone: the canal surface on the conic.
    Conic,
    /// One of two plane conics of two cylinders or cones: the canal surface on it.
    ConicPair,
    /// A quartic with a node where the offsets touch: the canal surface on it.
    NodalQuartic,
}

impl ExactClass {
    /// The class of a classified spine, if it is one kept as a definition.
    #[must_use]
    pub const fn of_spine(spine: BlendSpine) -> Option<Self> {
        match spine {
            BlendSpine::Line => Some(Self::Line),
            BlendSpine::Circle => Some(Self::Circle),
            BlendSpine::Point => Some(Self::Point),
            BlendSpine::Conic => Some(Self::Conic),
            BlendSpine::ConicPair => Some(Self::ConicPair),
            BlendSpine::NodalQuartic => Some(Self::NodalQuartic),
            BlendSpine::Traced => None,
        }
    }

    /// Its name, for a refusal.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Line => "line",
            Self::Circle => "circle",
            Self::Point => "point",
            Self::Chord => "chord",
            Self::Conic => "conic",
            Self::ConicPair => "conic pair",
            Self::NodalQuartic => "nodal quartic",
        }
    }
}

/// The definition of an exact round: its supports, its ball, its section, its leader and
/// what its class was read with.
#[derive(Debug, Clone)]
pub struct ExactRound {
    /// The class.
    pub class: ExactClass,
    /// The supports S1, S2 the ball rolls on (the faces the class was read off).
    pub(crate) supports: [Box<Surface>; 2],
    /// The ball's radius (0 for the chord, whose offsets are its inputs').
    pub(crate) radius: f64,
    /// The section's order: 1, the ball's circle; 0, the chord.
    pub(crate) order: u32,
    /// A chamfer's sizes (the chord, #2486).
    pub(crate) chamfer: Option<ChamferDefinition>,
    /// The order-0 section's sagitta (#15129): the arc's middle off the chord, away from the
    /// edge for a positive one; 0 for the chord. Always 0 for a round.
    pub(crate) sagitta: f64,
    /// The leader (the centre line), where the class's construction makes one.
    pub(crate) leader: Option<BSplineCurve>,
    /// What the class was read with beside the supports.
    pub(crate) inputs: ClassInputs,
    /// How the net's parameter runs along the leader (the identity in u as built; the
    /// net's reversals, reparametrisations and swaps move it).
    pub(crate) map: LeaderMap,
}

/// Not upstream (check-once): the content digest ([`crate::geom::content`]) of everything an
/// exact round's definition evaluates: its class, its supports' own digests, its radius,
/// section order, chamfer, sagitta, leader, class inputs and leader map. So the faces of a round
/// a later feature leaves as they were are met as clean by the body check, not tested against
/// the exact round again at every step after it. A support with no digest of its own (another
/// blend) leaves the round with none, as before.
impl crate::geom::content::Content for ExactRound {
    fn content(&self, d: &mut crate::geom::content::Digest) -> Option<()> {
        let Self {
            class,
            supports,
            radius,
            order,
            chamfer,
            sagitta,
            leader,
            inputs,
            map,
        } = self;
        d.tag(0xE7AC);
        for support in supports {
            support.as_ref().content(d)?;
        }
        d.f64(*radius);
        d.u64(u64::from(*order));
        d.f64(*sagitta);
        match leader {
            Some(leader) => {
                d.bool(true);
                leader.content(d)?;
            }
            None => d.bool(false),
        }
        // (plain numbers and tags: their derived debug text writes every double so that it
        // reads back exactly)
        let _ = std::fmt::write(d, format_args!("{class:?}|{chamfer:?}|{inputs:?}|{map:?}"));
        Some(())
    }
}

impl ExactRound {
    /// A definition of class `class` on copies of `supports`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a radius not finite and positive; those of copying a support.
    pub fn create(
        k: &Kernel,
        class: ExactClass,
        supports: [&Surface; 2],
        radius: f64,
        leader: Option<&BSplineCurve>,
        inputs: ClassInputs,
    ) -> Result<Self> {
        if !(radius.is_finite() && radius > 0.0) {
            return Err(SolidError::invalid_input(
                "surface::procedural_blend::exact::ExactRound::create",
                "the ball's radius is finite and positive",
            ));
        }
        // a support that is itself an exact round (a corner ball's rounds) is kept as its
        // surface: its definition is its own face's, so definitions never nest here
        let support = |s: &Surface| -> Result<Box<Surface>> {
            let mut c = s.copy(k)?;
            c.set_exact_round(None);
            Ok(Box::new(c))
        };
        let [a, b] = supports;
        Ok(Self {
            class,
            supports: [support(a)?, support(b)?],
            radius,
            order: 1,
            chamfer: None,
            sagitta: 0.0,
            leader: leader.cloned(),
            inputs,
            map: LeaderMap::default(),
        })
    }

    /// A chamfer, the chord (between planes, #2486; round a circle, #17875), of the sizes
    /// `chamfer`, on copies of `supports`, its offsets the inputs' (their sizes `chamfer`
    /// gives).
    ///
    /// # Errors
    ///
    /// `InvalidInput` where the sizes do not give the inputs' offsets; those of copying a
    /// support.
    pub fn chord(
        k: &Kernel,
        supports: [&Surface; 2],
        chamfer: ChamferDefinition,
        leader: Option<&BSplineCurve>,
        inputs: ClassInputs,
    ) -> Result<Self> {
        if !chord_sizes_match(k, supports, chamfer, &inputs)? {
            return Err(SolidError::invalid_input(
                "surface::procedural_blend::exact::ExactRound::chord",
                "the chamfer's sizes do not give its offsets",
            ));
        }
        let support = |s: &Surface| -> Result<Box<Surface>> {
            let mut c = s.copy(k)?;
            c.set_exact_round(None);
            Ok(Box::new(c))
        };
        let [a, b] = supports;
        Ok(Self {
            class: ExactClass::Chord,
            supports: [support(a)?, support(b)?],
            radius: 0.0,
            order: 0,
            chamfer: Some(chamfer),
            sagitta: 0.0,
            leader: leader.cloned(),
            inputs,
            map: LeaderMap::default(),
        })
    }

    /// A chamfer's sizes (the chord).
    #[must_use]
    pub const fn chamfer(&self) -> Option<&ChamferDefinition> {
        self.chamfer.as_ref()
    }

    /// The order-0 section bulged to an arc of `sagitta` between the feet (#15129, a weld
    /// bead): the chord's definition with the sagitta beside its sizes. A sagitta of 0 is the
    /// chord.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a definition that is not the chord, and for a sagitta not finite or
    /// past its bound at the chamfer's sizes ([`BeadDefinition::new`]).
    pub fn with_sagitta(mut self, sagitta: f64) -> Result<Self> {
        if sagitta == 0.0 {
            self.sagitta = 0.0;
            return Ok(self);
        }
        let (ExactClass::Chord, Some(chamfer)) = (self.class, self.chamfer) else {
            return Err(SolidError::invalid_input(
                "surface::procedural_blend::exact::ExactRound::with_sagitta",
                "only the chord (order 0) bulges to an arc",
            ));
        };
        BeadDefinition::new(chamfer, sagitta)?;
        self.sagitta = sagitta;
        Ok(self)
    }

    /// The order-0 section's sagitta: 0 for the chord and for every round.
    #[must_use]
    pub const fn sagitta(&self) -> f64 {
        self.sagitta
    }

    /// The class.
    #[must_use]
    pub const fn class(&self) -> ExactClass {
        self.class
    }

    /// `GetSupport(i)`: the surface S1 (0) or S2 (1) the ball rolls on.
    #[must_use]
    pub fn support(&self, i: usize) -> Option<&Surface> {
        self.supports.get(i).map(AsRef::as_ref)
    }

    /// The ball's radius.
    #[must_use]
    pub const fn radius(&self) -> f64 {
        self.radius
    }

    /// The section's order (1: the ball's circle; 0: the chord).
    #[must_use]
    pub const fn order(&self) -> u32 {
        self.order
    }

    /// The leader, where the class's construction makes one.
    #[must_use]
    pub const fn leader(&self) -> Option<&BSplineCurve> {
        self.leader.as_ref()
    }

    /// What the class was read with beside the supports.
    #[must_use]
    pub const fn inputs(&self) -> &ClassInputs {
        &self.inputs
    }

    /// How the net's parameter runs along the leader.
    #[must_use]
    pub const fn leader_map(&self) -> &LeaderMap {
        &self.map
    }

    /// The net's parameter in `u` (or v) became `w'` with `w = alpha + beta w'` (a
    /// reversal or reparametrisation of the net): the leader's map follows.
    pub(crate) fn reparametrize_map(&mut self, u: bool, alpha: f64, beta: f64) {
        self.map.reparametrize(u, alpha, beta);
    }

    /// The net's u and v swapped: the leader's map follows.
    pub(crate) fn swap_map(&mut self) {
        self.map.swap();
    }

    /// The net's certified distance from the definition: 0, the net is S.
    #[must_use]
    pub const fn bound(&self) -> f64 {
        0.0
    }

    /// Re-certifies `net` against this definition: the supports classified again are of
    /// this class, and the net lies on the class's surface derived from them
    /// ([`check_exact_net`]). A round of the circle class is certified on its own torus
    /// instead ([`ExactRound::supports_distance`]). Returns the distance proved, 0.
    ///
    /// # Errors
    ///
    /// `InvalidInput` naming what fails: supports of another class, a class with no
    /// surface from them, a net off it; those of reading the supports' quadrics and the
    /// net's NURBS form.
    ///
    /// It proves whatever the kernel's "Certify geometry" setting: a round keeps this definition
    /// only where it is proved, and the proof is an identity on the net's control points, so it
    /// costs little. Taken unproved with the setting off, a net off its surface was kept with a
    /// bound of 0 and no mark, and the first reader that certifies refused the body (T-4533).
    /// Reading a record with the setting off takes the stated bound without this
    /// ([`super::convert::definition_surface`], §4.7).
    pub fn recertify(&self, k: &Kernel, net: &Surface) -> Result<f64> {
        if self.class == ExactClass::Circle {
            self.supports_distance(k, net)?;
            return Ok(0.0);
        }
        let [a, b] = &self.supports;
        let blend = classify_supports(k, [a, b], &self.inputs)?;
        // (#17875) the chord of the circle class: a line turned about the faces' axis
        if self.class == ExactClass::Chord && blend.spine == BlendSpine::Circle {
            self.circle_chord_distance(k, net, &blend)?;
            return Ok(0.0);
        }
        // the chord (#2486): a line spine between planes, of sizes that give its offsets
        let (reclassified, surface) = if self.class == ExactClass::Chord {
            let planes = blend.faces.iter().all(|f| f.kind == QuadricKind::Plane);
            let sized = match self.chamfer {
                Some(c) if planes => chord_sizes_match(k, [a, b], c, &self.inputs)?,
                _ => false,
            };
            let chord = blend.spine == BlendSpine::Line && planes && sized;
            (
                chord.then_some(ExactClass::Chord.name()),
                arc_section_implicit(&blend, self.sagitta).map(ClassSurface::Implicit),
            )
        } else {
            (
                ExactClass::of_spine(blend.spine).map(ExactClass::name),
                class_surface(&blend, self.leader.as_ref(), &self.map),
            )
        };
        check_exact_net(
            k,
            net,
            &ExactNetCheck {
                class: self.class.name(),
                reclassified,
                surface,
            },
        )?;
        Ok(0.0)
    }

    /// A round of the circle class: the torus `net` is ([`own_torus`]: its revolution's
    /// axis and generating circle, or its torus label), proved to hold its form to rounding
    /// ([`lies_on`]),
    /// and how far that torus is from the class's torus derived from the supports
    /// ([`class_surface`]): returned, refused past the tolerance the class was read within.
    ///
    /// The class is read within the body's tolerance. Supports only that close to it (a plane
    /// 1e-13 off square to a cylinder's axis, read from a record) have no torus touching both
    /// exactly, so the round the solver builds, tangent to the supports as they are, is on a
    /// torus of its own. Its definition is that torus, at bound 0, a stated distance from the
    /// supports' class.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for supports of another class or with no torus, a net of no torus, a
    /// net off its torus, or a torus further from the class's than the tolerance; those of
    /// reading the supports' quadrics, the net's NURBS form and [`lies_on`].
    pub fn supports_distance(&self, k: &Kernel, net: &Surface) -> Result<f64> {
        let refused = |why| SolidError::invalid_input(OP_CIRCLE, why);
        let [a, b] = &self.supports;
        let blend = classify_supports(k, [a, b], &self.inputs)?;
        if ExactClass::of_spine(blend.spine) != Some(ExactClass::Circle) {
            return Err(refused(
                "the supports classified again are not of the class the definition names",
            ));
        }
        let Some(ClassSurface::Implicit(Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        })) = class_surface(&blend, self.leader.as_ref(), &self.map)
        else {
            return Err(refused("the supports give the class no torus"));
        };
        let form = crate::blend::fillet_section::station::as_b_spline(k, net)?
            .ok_or_else(|| refused("the net has no NURBS form to check"))?;
        let own = own_torus(net)?.ok_or_else(|| refused("the net is no torus"))?;
        if !lies_on(&form, &own)? {
            return Err(refused("the net is off its own torus"));
        }
        let Implicit::Torus {
            centre: c,
            axis: d,
            major: big_r,
            minor: r,
        } = own
        else {
            return Err(refused("the net's own surface is no torus"));
        };
        // every point of the net's torus moves to the class's torus by at most: the turn of
        // its axis (an angle, over the torus's reach from its centre), the move of its
        // centre, and the change of its radii
        let turn = det::atan2(d.cross(axis).length(), d.dot(axis).abs());
        let distance =
            turn * (big_r + r) + (c - centre).length() + (big_r - major).abs() + (r - minor).abs();
        let within = matches!(
            distance.partial_cmp(&self.inputs.tol),
            Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal)
        );
        if !within {
            return Err(refused(
                "the net's torus is further from the class's than the tolerance",
            ));
        }
        Ok(distance)
    }

    /// Not the fork (#17875): a chamfer of the circle class (the chord turned about the
    /// faces' common axis, WR-421): the surface `net` is by its own form ([`own_chord`]: a
    /// cone or cylinder label, a plane, or a revolution of a line), proved to hold that form
    /// to rounding ([`lies_on`]), and how far it is from the class's surface through the
    /// feet ([`circle_chord_implicit`]: a cone, or for feet at one height the plane of the
    /// annulus) over the net. Two cones: the turn of the net's axis over its reach from the
    /// class's axis point (with the turn's second-order move of the heights along the slope),
    /// its axis's distance from the class's, and the larger of the radii's differences at
    /// the net's lowest and highest points along the axis (the radii are linear in the
    /// height, so the difference is largest at an end). Two planes: the turn over the reach
    /// and the distance between them along the class's axis. The extents are the net's
    /// control points' (the net lies in their hull), and the sum is grown by the rounding of
    /// its terms. The net is turned from station points the solver traced, so, as the circle
    /// class's torus ([`ExactRound::supports_distance`]), it is its own surface, a stated
    /// distance from the class's: returned, refused past the tolerance the class was read
    /// within.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for sizes that do not give the offsets, a sagitta, supports with no
    /// surface of the class, a net of no such form or off it, a net and class of different
    /// forms (a cone against a plane) or further apart than the tolerance; those of reading
    /// the net's NURBS form and [`lies_on`].
    fn circle_chord_distance(
        &self,
        k: &Kernel,
        net: &Surface,
        blend: &crate::blend::fillet_exact::class::ExactBlend,
    ) -> Result<f64> {
        let refused = |why| SolidError::invalid_input(OP_CIRCLE_CHORD, why);
        let sized = self
            .chamfer
            .is_some_and(|c| c.holds(self.inputs.offsets.map(f64::abs)));
        if !sized {
            return Err(refused("the chord's sizes do not give its offsets"));
        }
        if self.sagitta != 0.0 {
            return Err(refused("a chord turned about an axis has no sagitta"));
        }
        let class = circle_chord_implicit(blend)
            .ok_or_else(|| refused("the supports give the chord no surface"))?;
        let form = crate::blend::fillet_section::station::as_b_spline(k, net)?
            .ok_or_else(|| refused("the net has no NURBS form to check"))?;
        let own = own_chord(net)?.ok_or_else(|| refused("the net is no cone, plane or annulus"))?;
        if !lies_on(&form, &own)? {
            return Err(refused("the net is off its own surface"));
        }
        // the net's control points (it lies in their hull), homogeneous where rational
        let nurb = form
            .gw_nurb()
            .ok_or_else(|| refused("the net has no NURBS form to check"))?;
        let mut points = Vec::new();
        for c in nurb.cpts().into_iter().flatten() {
            #[allow(clippy::float_cmp)] // the "no weight" marker, as stored
            let w = if c.w == crate::nurbs::math::NOW {
                1.0
            } else {
                c.w
            };
            if !(w.is_finite() && w > 0.0) {
                return Err(refused("the net's weights are not positive"));
            }
            points.push(Vec3::new(c.x, c.y, c.z) * (1.0 / w));
        }
        let distance = match (class, own) {
            (
                Implicit::Cone {
                    origin: o,
                    axis: d,
                    radius: r,
                    tan_angle: t,
                },
                Implicit::Cone {
                    origin: o2,
                    axis: d2,
                    radius: r2,
                    tan_angle: t2,
                },
            ) => {
                let (mut reach, mut low, mut high) = (0.0_f64, f64::INFINITY, f64::NEG_INFINITY);
                for x in &points {
                    reach = reach.max((*x - o).length());
                    let h = (*x - o).dot(d);
                    low = low.min(h);
                    high = high.max(h);
                }
                let sense = d2.dot(d).signum();
                let turn = det::atan2(d2.cross(d).length(), d2.dot(d).abs());
                let shift = o2 - o;
                let apart = (shift - d * shift.dot(d)).length();
                let z0 = shift.dot(d);
                // the radii at height h along the class's axis, the net's taken sign by sign
                // (its implicit squares them), the better of the two signs over both ends
                let gap = |sign: f64| {
                    [low, high]
                        .into_iter()
                        .map(|h| ((r + t * h) - sign * (r2 + t2 * sense * (h - z0))).abs())
                        .fold(0.0_f64, f64::max)
                };
                let scale = reach + r.abs() + r2.abs() + shift.length();
                turn * reach * (1.0 + t2.abs())
                    + apart
                    + gap(1.0).min(gap(-1.0))
                    + 64.0 * f64::EPSILON * scale * (1.0 + t.abs() + t2.abs())
            }
            (
                Implicit::Plane {
                    origin: o,
                    normal: n,
                },
                Implicit::Plane {
                    origin: o2,
                    normal: n2,
                },
            ) => {
                let reach = points
                    .iter()
                    .map(|x| (*x - o).length())
                    .fold(0.0_f64, f64::max);
                let turn = det::atan2(n2.cross(n).length(), n2.dot(n).abs());
                turn * (reach + (o2 - o).length())
                    + (o2 - o).dot(n).abs()
                    + 64.0 * f64::EPSILON * (reach + (o2 - o).length())
            }
            _ => return Err(refused("the net is not of the chord's form")),
        };
        let within = matches!(
            distance.partial_cmp(&self.inputs.tol),
            Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal)
        );
        if !within {
            return Err(refused(
                "the net is further from the chord's surface than the tolerance",
            ));
        }
        Ok(distance)
    }

    /// Moves the definition with its net (`Transform`): the supports, the leader and the
    /// centre by the same motion; a uniform scale scales the radius, the offsets and the
    /// tolerance with them.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a scale that is not uniform and positive (no exact round stays
    /// one under it); those of the supports' and the leader's transforms.
    pub fn transform(
        &mut self,
        k: &Kernel,
        rotate_n_move: &Axis2Placement,
        scale: Option<Vec3>,
        depth: usize,
    ) -> Result<()> {
        let mut factor = 1.0;
        if let Some(sc) = scale {
            #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
            if !are_same(sc.x, sc.y) || !are_same(sc.x, sc.z) || !(sc.x > EFF_ZERO) {
                return Err(SolidError::invalid_input(
                    OP_TRANSFORM,
                    "an exact round moves rigidly or by a uniform scale",
                ));
            }
            factor = sc.x;
        }
        for support in &mut self.supports {
            support.transform_at_depth(k, rotate_n_move, scale, depth + 1)?;
        }
        if let Some(leader) = self.leader.as_mut() {
            leader.transform(rotate_n_move, scale)?;
        }
        let c: Point3 = self.inputs.centre * factor;
        self.inputs.centre = rotate_n_move.transform_point(c);
        for o in &mut self.inputs.offsets {
            *o *= factor;
        }
        self.inputs.tol *= factor;
        self.radius *= factor;
        self.chamfer = self.chamfer.map(|c| c.scaled(factor));
        self.sagitta *= factor;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::extent2d::Extent2d;
    use crate::geom::vector2d::Point2;
    use crate::math::Vec2;
    use crate::surface::plane::Plane;
    use crate::surface::procedural_blend::chamfer::ChamferSize;
    use crate::surface::procedural_blend::convert::{exact_rebuild, exact_to_record};
    use crate::surface::procedural_blend::record::ChamferSizeRecord;

    /// check-once: a face keeping an exact round (here a chamfer's chord between two planes) has
    /// a content digest, so the body check keeps it clean: the same for its copy, another for
    /// other sizes, and another again for its bare net.
    #[test]
    fn a_face_keeping_an_exact_round_has_a_digest() {
        use crate::geom::content::{Content, Digest};
        let k = Kernel::default();
        let domain = Extent2d::from_points(Point2::new(-2.0, -2.0), Point2::new(2.0, 2.0));
        let plane = |origin, along| {
            let mut plane = Plane::new(origin, along, Vec3::Z, Vec2::new(1.0, 1.0), &domain);
            plane.make_nurb().unwrap();
            Surface::from(plane)
        };
        let ray = Vec3::new(0.6, 0.8, 0.0);
        let supports = [plane(Vec3::ZERO, Vec3::X), plane(Vec3::ZERO, ray)];
        let wedge = det::acos(0.6);
        let face = |[d0, d1]: [f64; 2]| {
            let foot0 = Vec3::X * d0;
            let foot1 = ray * d1;
            let centre = Point3::new(d0, (d1 - d0 * ray.x) / ray.y, 0.0);
            let mut net = plane(foot0, (foot1 - foot0).unitize().unwrap());
            let size = ChamferDefinition::new(ChamferSize::Distances([d0, d1]), wedge).unwrap();
            let inputs = ClassInputs {
                uv: [Point2::new(d0, 0.0), Point2::new(d1, 0.0)],
                offsets: [-centre.y, (centre - foot1).dot(ray.cross(Vec3::Z))],
                centre,
                tol: 1e-8,
                ball_on_collapsed: false,
                radii_can_change: false,
            };
            let bare = net.clone();
            let def =
                ExactRound::chord(&k, [&supports[0], &supports[1]], size, None, inputs).unwrap();
            net.set_exact_round(Some(def));
            (net, bare)
        };
        let digest = |s: &Surface| {
            let mut d = Digest::new();
            s.content(&mut d).map(|()| d.finish())
        };
        let (a, bare) = face([1.0, 0.25]);
        let id = digest(&a);
        assert!(id.is_some(), "a face keeping an exact round has a digest");
        assert_eq!(id, digest(&a.clone()), "its copy has the same");
        assert_ne!(
            id,
            digest(&face([1.0, 0.5]).0),
            "other sizes, another digest"
        );
        assert_ne!(id, digest(&bare), "the bare net is another content");
    }

    #[test]
    fn a_chamfer_record_retains_which_side_of_each_foot_its_centre_lies_on() {
        let k = Kernel::default();
        let domain = Extent2d::from_points(Point2::new(-2.0, -2.0), Point2::new(2.0, 2.0));
        let plane = |origin, along| {
            let mut plane = Plane::new(origin, along, Vec3::Z, Vec2::new(1.0, 1.0), &domain);
            plane.make_nurb().unwrap();
            Surface::from(plane)
        };
        // The setback rays enclose a 3:4:5 angle. Their UV normals point out of the
        // wedge on the first support and into it on the second.
        let ray = Vec3::new(0.6, 0.8, 0.0);
        let supports = [plane(Vec3::ZERO, Vec3::X), plane(Vec3::ZERO, ray)];
        let wedge = det::acos(0.6);
        let short = [1.0, 0.25];
        let long = [1.65625, 1.34375];
        // The short and long sections have the same normal offset lengths (7/16 and
        // 17/16), but their centres lie on opposite sides of the plane y=0. At its
        // crossing, a few ulps of rounding in the stored setback remain admissible.
        let below = [1.0, 0.6 - 2.0 * f64::EPSILON];
        let above = [1.0, 0.6 + 2.0 * f64::EPSILON];
        for (distances, replacement, should_rebuild) in [
            (short, long, false),
            (long, short, false),
            (below, above, true),
        ] {
            let [d0, d1] = distances;
            let foot0 = Vec3::X * d0;
            let foot1 = ray * d1;
            // The centre projects onto foot0 at x=d0 and onto foot1 at centre·ray=d1.
            let centre = Point3::new(d0, (d1 - d0 * ray.x) / ray.y, 0.0);
            let mut net = plane(foot0, (foot1 - foot0).unitize().unwrap());
            let size = ChamferDefinition::new(ChamferSize::Distances(distances), wedge).unwrap();
            let inputs = ClassInputs {
                uv: [Point2::new(d0, 0.0), Point2::new(d1, 0.0)],
                offsets: [-centre.y, (centre - foot1).dot(ray.cross(Vec3::Z))],
                centre,
                tol: 1e-8,
                ball_on_collapsed: false,
                radii_can_change: false,
            };
            let def =
                ExactRound::chord(&k, [&supports[0], &supports[1]], size, None, inputs).unwrap();
            net.set_exact_round(Some(def));
            let mut record = exact_to_record(&k, &net).unwrap();
            exact_rebuild(&Kernel::default(), &record).unwrap();
            record.chamfer.as_mut().unwrap().size = ChamferSizeRecord::Distances(replacement);
            assert_eq!(
                exact_rebuild(&Kernel::default(), &record).is_ok(),
                should_rebuild
            );
        }
    }
}
