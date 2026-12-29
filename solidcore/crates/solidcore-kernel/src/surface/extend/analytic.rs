//! A plane, cone, sphere or torus extended past the sides of its box by its own NURBS net
//! continued Natural ([`Surface::extended_sides`] on an analytic kind), still on its analytic
//! surface.
//!
//! Not upstream: upstream extends an analytic's NURB as any B-spline's. Here (owner,
//! 2026-11-04, the ball patch's rule) the analytic's OWN net is continued Natural past each
//! side (the homogeneous polynomial of its end span carried on), so the source's net, knots
//! and parameters stay bit for bit (a straight direction's end points to rounding, below): a face keeps its UV trims on the result (the shell's
//! extended offset replaces the face's surface with UV trim creation off). Widening the
//! analytic itself ([`Surface::continued`]) rebuilds its canonical form over the wider STEP
//! box, which moves every kept UV trim. The continuation gives the extension's parameters;
//! its points are then built from the analytic's definition (below), and the result is
//! certified on the analytic on its net ([`lies_on`]), within its rounding. It is a
//! B-spline, carrying the source's kept exact round where it has one (#2487); an offset
//! surface of an analytic is the offset of its base so extended.
//!
//! **The extension from the definition.** The continuation is the same polynomial, but the
//! source's net is on the analytic only to its rounding, and carrying a short span far
//! carries that residual out with it, `(1 + 2 e / L)` times per degree for a span of length
//! `L` continued by `e`: a 5.8 mm plane continued 547 mm each way is 6e-11 off its plane.
//! So the points past the joint are not taken from the continuation but built on the
//! analytic from its own data, at the place the continuation puts them (`on_definition`):
//! - a plane's: the plane's point at the continued point's own coordinates in the plane
//!   (its origin plus its two axes, the part along the normal dropped);
//! - a cone's along its rulings: at the continued point's height on the axis, at the cone's
//!   radius there, in the row's own direction from the axis and at its own scale;
//! - round the axis (a cone, a sphere, a torus): each row a circle about the axis, its arc
//!   past the joint the joint's point turned about the axis by the angle the continuation
//!   reached, its middle on the bisector at the radius over `cos` of half that angle, its
//!   weights the continuation's at its ends and `cos` of the half angle times their
//!   geometric mean between (the rational quadratic arc's own condition);
//! - a sphere's meridian or a torus's tube: the profile circle in the plane through the
//!   axis, turned the same way about its own centre, carried to every row as the form
//!   revolves it.
//!
//! Each new point is then as near the analytic as one evaluation of its data rounds,
//! whatever the reach; only where along the analytic it lies comes from the continuation,
//! and that only moves it on the analytic. The rows round the axis and along a meridian or
//! tube must be rational quadratic arcs (every analytic form is), refused as unsupported
//! otherwise.
//!
//! A surface of revolution whose generator is an arc of one circle is a torus but for its
//! label (the offset of a round about a circle is one, and the offset extends it as itself).
//! Its sides round the axis are extended here as a torus's, on the torus its arc reads,
//! proved on its form first ([`revolution_turned_on`]); its sides along the generator are
//! left to [`Surface::extended_sides`], as any revolution's.
//!
//! A torus so extended is a B-spline, and its parameters past the source's box are not a
//! torus's: it has no label again. A caller that carries it on once more reads the torus off
//! its form ([`TorusForm`]) and extends it here from the same definition.
//!
//! A plane follows the same rule for a caller keeping its trims (owner, 2026-11-04;
//! [`Surface::extended_sides_keeping_parameters`]): its bilinear net continued, a B-spline
//! whose parameters over the source's box are the plane's own bit for bit, where widening the
//! plane ([`Surface::continued`]) handed back a plane kind the shell's offset takes other
//! branches for. Its form is straight both ways, so every continuity is its continuation.
//!
//! **Straight directions.** Across a side where the form is of degree 1 (a plane either way,
//! a cone along its rulings) the continuation is the end span's own line, so its joint knot
//! is removed exactly and the span is widened (`joint_removed`): the result is again one
//! straight span there, as the kind's canonical form is and its recognisers read it (a cone's
//! form must have its two end circles only), on the same parameters. The source's end control
//! points are then the widened span's points at the old ends, to their rounding (the plane's
//! corners, a ruling's ends); its other points, its knots and its parameters stay bit for
//! bit.
//!
//! A side is left where the analytic closes in its direction (a full turn), where the side
//! is not proved longer than a point (a pole or an apex), or a plane's side at
//! `+-INFINITE_PARAMETER`, as [`Surface::extended_sides`] leaves them; where no side is
//! extendable the result is the source itself. A side whose reach is below its resolution
//! ([`SideExtension::Unchanged`]) is extendable: with no side extended, the result is the
//! form itself (the same B-spline family as any extension). Every other side asked is extended `distance` across it, capped (said so,
//! [`SideExtension::UpToLimit`]):
//! - **round the axis**, no farther than a quarter of the turn the source leaves open (the
//!   shell's rule for a round, WR-532), so it never laps itself; farther only to hold the runs
//!   the caller names (**Runs**, below), or for a caller that keeps the ends apart
//!   ([`apart_reach`]; not one that asks for a straight run-off, `Tangent` or `Ruled`);
//! - **along the generator**, never past the cone's apex or the sphere's pole, and never past
//!   the torus's full turn of its tube; for a caller that keeps the tube's two ends apart
//!   ([`Surface::extended_sides_apart`]), a little less than half of the turn it leaves open
//!   ([`APART`]), and well short of where its last arc's parameters run to infinity
//!   ([`EVEN`]), which is half of that turn where the tube is one arc.
//!
//! **The distance** across a side is measured at the side's middle on the iso across it, in
//! closed form on the analytic: the iso is certified (on its homogeneous control points, within
//! their rounding) in a plane normal to the axis (round it: a parallel, a circle about the
//! axis), in a plane through the axis (a sphere's meridian, a great circle; a torus's tube, the
//! circle of the minor radius about its centre), or straight (a cone's ruling or a plane's
//! iso, of degree 1).
//! Its length is the circle's radius times the angle swept from the side through the
//! extension's middle point to its end, or the ruling's chord. The extension parameter is
//! solved for the distance (or the cap) by bisection on that closed form, met to `1e-12` of it.
//!
//! **Runs.** A caller that knows how far round the axis its work goes names it as runs
//! ([`AxisRun`], [`Surface::extended_sides_to_hold`]). Where every run ends within the turn the
//! sides get without them, they change nothing. Where one does not, each side turns as far as its
//! own runs ask and a quarter of what is left open past them all ([`turn_reaches`]): with
//! nothing asked that is the rule above, and the two sides together stay short of the open turn
//! whatever is asked. A side with a run is turned on in arcs of a quarter turn at most
//! ([`turn_side`]), since the source's own conic continued holds less than half a turn. Runs that together take the whole open turn are refused
//! ([`ExtendRefusal::OverATurn`]): the surface would lap itself.
//!
//! **Weights.** An extension whose weights are not all positive is refused
//! ([`ExtendRefusal::WeightVanishes`]) naming the longest distance found whose weights are.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::ball::{knot_box, reach, source_iso, Built, Probe};
use super::sides::{round_the_axis, AxisRun, ExtendedSides, Keeping, SideExtension};
use super::{below_resolution, keeps, Continuity, ExtendRefusal, Local};
use crate::error::surface::SurfaceFailure;
use crate::error::{Result, SolidError};
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::INFINITE_PARAMETER;
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::nurbs::math::CPoint;
use crate::nurbs::math::{gamma, NOW};
use crate::nurbs::srf_basic::{Direction, Surface as Net};
use crate::nurbs::srf_tool::p1::{decompose_to_bez, extract_iso_crv};
use crate::surface::implicit::{lies_on, AnalyticSupport, Implicit, SupportKind};
use crate::surface::offset_surface::{
    arc_spans, generator_is_circle, OffsetSurface, WeightedPoint, SS_UNKNOWN,
};
use crate::surface::side::{Across, BoxSide, Bracket};
use crate::surface::surface::{Surface, SurfaceKind};
use std::f64::consts::{FRAC_PI_2, PI};

const OP: &str = "surface::extend::analytic::analytic_extended_sides";

/// A full turn, radians.
const TURN: f64 = 2.0 * PI;

/// How much of the turn a torus's tube leaves open a side runs on for at most where the two ends
/// are to stay apart ([`Keeping::ends_apart`]): half of it, less a ten-thousandth, so that the ends
/// are a five-thousandth of it from each other.
const APART: f64 = 0.4999;

/// How much of the way to where its parameters run to infinity a torus's last arc is carried on at
/// most where the ends are to stay apart, and before a side goes on by new arcs ([`tube_side_on`]).
/// How far that way is, [`left_on_last_arc`] says. A tube 10 degrees round carried on by [`APART`]
/// of its open turn would be 37000 times as long in parameter as it was, and a trim could not be
/// built on it; at nine tenths of the way it is 74 times.
const EVEN: f64 = 0.9;

/// The widest single arc a side round the tube goes on by ([`tube_side_on`]): 150 degrees, its
/// middle weight `cos 75 = 0.26` of its ends'. As few arcs as can be, since the surface's second
/// derivatives jump where two of them join, and a curve carried on across there by the parameter is
/// fitted the worse for it.
const WIDEST_ARC: f64 = PI * 5.0 / 6.0;

fn refused(refusal: ExtendRefusal, distance: Option<f64>) -> SolidError {
    SolidError::ExtendRefused {
        operation: OP,
        refusal,
        distance,
    }
}

/// The iso across a side, by the analytic's closed form.
#[derive(Debug, Clone, Copy)]
enum Iso {
    /// A circle about the axis, in a plane normal to it.
    Parallel,
    /// A sphere's great circle through its poles, of the sphere's radius.
    Meridian { radius: f64 },
    /// A torus's tube circle, of its minor radius about the point at its major radius.
    Tube { major: f64, minor: f64 },
    /// A cone's straight ruling.
    Ruling,
}

/// The analytic's axis and the data its caps need.
#[derive(Debug, Clone, Copy)]
struct Frame {
    /// A point of the axis (the sphere's or torus's centre).
    origin: Vec3,
    /// The unit axis.
    axis: Vec3,
    /// A cone's apex, if it has one (not a cylinder).
    apex: Option<Vec3>,
    /// The points' absolute size, for the rounding.
    size: f64,
    /// A quarter of the turn the source leaves open round the axis, radians.
    quarter: f64,
    /// The turn a side along a torus's tube runs on for at most, radians: what the tube leaves
    /// open, or [`APART`] of it (0 for the other kinds).
    tube_left: f64,
    /// Whether the two ends round the tube, and round the axis, are to stay apart ([`EVEN`],
    /// [`apart_reach`]).
    ends_apart: bool,
    /// Whether a side round the tube runs on by new arcs where the distance is past what its last
    /// arc can be carried on by ([`tube_side_on`]).
    arcs_on: bool,
    /// Whether u runs round the axis, for a form with no label that says so ([`ConeForm`]).
    u_round: Option<bool>,
}

impl Frame {
    /// Whether `side` of `carrier` runs on round the axis.
    fn round_the_axis(&self, carrier: &Surface, side: BoxSide) -> bool {
        self.u_round.map_or_else(
            || round_the_axis(carrier, side) == Some(true),
            |u_round| side.is_u() == u_round,
        )
    }
}

/// `s`, an analytic kind (cone, sphere, or a `Natural` torus; a plane where `keep` says its
/// parameters are kept) or an offset surface of one, extended past the sides `asked` of its
/// natural box by `distance`, round the axis as far as the runs of `keep` ask and round a torus's
/// tube with its ends apart where it says so (module docs); `None` for any other kind (including
/// a torus asked for a non-`Natural` continuity, whose round-the-axis sides are handled by
/// [`revolution_turned_on`] and whose tube sides are then extended as asked).
pub(super) fn analytic_extended_sides(
    k: &Kernel,
    s: &Surface,
    asked: &[BoxSide],
    how: Continuity,
    distance: f64,
    keep: Keeping<'_>,
) -> Result<Option<ExtendedSides>> {
    let mut offsets = Vec::new();
    let mut carrier = s;
    while let SurfaceKind::OffsetSurface(o) = carrier.kind() {
        offsets.push(o.offset_distance());
        carrier = o.base_surface();
    }
    let plane = matches!(carrier.kind(), SurfaceKind::Plane(_));
    let torus_natural =
        how == Continuity::Natural && matches!(carrier.kind(), SurfaceKind::Torus(_));
    if !(plane && keep.parameters
        || torus_natural
        || matches!(
            carrier.kind(),
            SurfaceKind::Cone(_) | SurfaceKind::Sphere(_)
        ))
    {
        return Ok(None);
    }
    if !(distance.is_finite() && distance > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "the distance is not finite and positive",
        ));
    }
    // the form proved on its label once; its continuation is certified at the end
    let support = AnalyticSupport::check(k, carrier)?;
    let implicit = support.implicit();
    let form = crate::blend::fillet_section::station::as_b_spline(k, carrier)?
        .ok_or_else(|| {
            SolidError::surface(
                OP,
                SurfaceFailure::Defect {
                    why: "the carrier has no B-spline form, though `AnalyticSupport::check` just made the same form of it and proved it on its kind",
                },
            )
        })?
        .into_owned();
    let step = carrier.step_uv_domain();
    let open = TURN - step.u_interval().length().to_radians();
    let (frame, along) = match implicit {
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } => (
            Frame {
                origin,
                axis,
                apex: (tan_angle != 0.0).then(|| origin + axis * (-radius / tan_angle)),
                size: 0.0,
                quarter: 0.25 * open,
                tube_left: 0.0,
                ends_apart: keep.ends_apart,
                arcs_on: false,
                u_round: None,
            },
            Iso::Ruling,
        ),
        Implicit::Sphere { centre, radius } => {
            let AnalyticSupport::Sphere { placement, .. } = support else {
                return Err(SolidError::surface(
                    OP,
                    SurfaceFailure::Defect {
                        why: "the support is not the sphere its implicit form says, though `implicit` gives a sphere's form only of a sphere's support",
                    },
                ));
            };
            (
                Frame {
                    origin: centre,
                    axis: placement.x_axis().cross(placement.y_axis()),
                    apex: None,
                    size: radius,
                    quarter: 0.25 * open,
                    tube_left: 0.0,
                    ends_apart: keep.ends_apart,
                    arcs_on: false,
                    u_round: None,
                },
                Iso::Meridian { radius },
            )
        }
        Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        } => (
            Frame {
                origin: centre,
                axis,
                apex: None,
                size: major + minor,
                quarter: 0.25 * open,
                tube_left: (TURN - step.v_interval().length().to_radians())
                    * if keep.ends_apart { APART } else { 1.0 },
                ends_apart: keep.ends_apart,
                arcs_on: false,
                u_round: None,
            },
            Iso::Tube { major, minor },
        ),
        // straight both ways (its form is bilinear), never capped
        Implicit::Plane { origin, normal } => (
            Frame {
                origin,
                axis: normal,
                apex: None,
                size: 0.0,
                quarter: 0.0,
                tube_left: 0.0,
                ends_apart: false,
                arcs_on: false,
                u_round: None,
            },
            Iso::Ruling,
        ),
    };
    extended_on(
        k,
        s,
        (carrier, &offsets),
        form,
        (implicit, frame, Some(along)),
        (open, keep.runs),
        (asked, distance),
    )
    .map(Some)
}

/// `s`, a torus or a surface of revolution whose generator is an arc of one circle, or an
/// offset surface of one, with its sides round the axis among `asked` extended `distance` as
/// a torus's are (module docs: up to a quarter of the turn it leaves open, farther to hold
/// the runs of `keep` or where it says the ends are to stay apart); its other sides are left [`SideExtension::NotAsked`], for the caller to extend as
/// asked. For a torus this is used on non-`Natural` continuities (`Ruled`, `Tangent`, `Curvature`), so its tube sides
/// extend with the requested continuity just as a revolved circle arc's do. For a revolution,
/// the torus is read off its generator's circle (`generator_is_circle`, whatever curve the
/// generator was made from) and proved on its NURB form by [`lies_on`] first. `None` for any
/// other surface, and for a revolution whose form is off the torus read.
///
/// # Errors
///
/// `InvalidInput` for a distance not finite and positive; those of reading the arc, making
/// the form, proving it on the torus and of the extension.
pub(super) fn revolution_turned_on(
    k: &Kernel,
    s: &Surface,
    asked: &[BoxSide],
    distance: f64,
    keep: Keeping<'_>,
) -> Result<Option<ExtendedSides>> {
    let mut offsets = Vec::new();
    let mut carrier = s;
    while let SurfaceKind::OffsetSurface(o) = carrier.kind() {
        offsets.push(o.offset_distance());
        carrier = o.base_surface();
    }
    if matches!(carrier.kind(), SurfaceKind::Torus(_)) {
        if !(distance.is_finite() && distance > 0.0) {
            return Err(SolidError::invalid_input(
                OP,
                "the distance is not finite and positive",
            ));
        }
        let support = AnalyticSupport::check(k, carrier)?;
        let implicit = support.implicit();
        let Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        } = implicit
        else {
            return Err(SolidError::surface(
                OP,
                SurfaceFailure::Defect {
                    why: "the support is not the torus its carrier kind says",
                },
            ));
        };
        let form = crate::blend::fillet_section::station::as_b_spline(k, carrier)?
            .ok_or_else(|| {
                SolidError::surface(
                    OP,
                    SurfaceFailure::Defect {
                        why: "the carrier has no B-spline form, though `AnalyticSupport::check` just made the same form of it and proved it on its kind",
                    },
                )
            })?
            .into_owned();
        let open = TURN - carrier.step_uv_domain().u_interval().length().to_radians();
        let frame = Frame {
            origin: centre,
            axis,
            apex: None,
            size: major + minor,
            quarter: 0.25 * open,
            tube_left: 0.0,
            ends_apart: keep.ends_apart,
            arcs_on: false,
            u_round: None,
        };
        return extended_on(
            k,
            s,
            (carrier, &offsets),
            form,
            (implicit, frame, None),
            (open, keep.runs),
            (asked, distance),
        )
        .map(Some);
    }
    if !matches!(carrier.kind(), SurfaceKind::SurfOfRevolution(_)) {
        return Ok(None);
    }
    // its generator read off its NURB form, whatever curve it was made from (a B-spline arc
    // or a circle), as the offset reads it; a NURB that cannot be made is not one
    let Ok(SurfaceKind::SurfOfRevolution(rev)) = carrier.kind_with_nurb(k) else {
        return Ok(None);
    };
    let Some((circle, _)) = generator_is_circle(rev) else {
        return Ok(None);
    };
    if !(distance.is_finite() && distance > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "the distance is not finite and positive",
        ));
    }
    let Some(form) = crate::blend::fillet_section::station::as_b_spline(k, carrier)? else {
        return Ok(None);
    };
    let form = form.into_owned();
    // the torus: about the axis through the circle's foot on it, of the circle's distance from
    // the axis and its radius (to the net's first point, an end of the generator's arc)
    let position = rev.position();
    let axis = position.x_axis().cross(position.y_axis());
    let from = circle - position.origin();
    let height = axis.dot(from);
    let centre = position.origin() + axis * height;
    let major = (from - axis * height).length();
    let Some(first) = form
        .gw_nurb()
        .and_then(|n| n.cpts().first().and_then(|r| r.first()).copied())
    else {
        return Ok(None);
    };
    let w = if first.w == NOW { 1.0 } else { first.w };
    let minor = (Vec3::new(first.x / w, first.y / w, first.z / w) - circle).length();
    let implicit = Implicit::Torus {
        centre,
        axis,
        major,
        minor,
    };
    if !lies_on(&form, &implicit)? {
        return Ok(None);
    }
    let open = TURN
        - (rev.end_angle_deg() - rev.start_angle_deg())
            .abs()
            .to_radians();
    let frame = Frame {
        origin: centre,
        axis,
        apex: None,
        size: major + minor,
        quarter: 0.25 * open,
        tube_left: 0.0,
        ends_apart: keep.ends_apart,
        arcs_on: false,
        u_round: None,
    };
    extended_on(
        k,
        s,
        (carrier, &offsets),
        form,
        (implicit, frame, None),
        (open, keep.runs),
        (asked, distance),
    )
    .map(Some)
}

/// How far (mm) a form may be from the torus fitted to it for its spans to be read
/// ([`kind_of_a_span`]): the torus taken is one the whole form is proved on ([`lies_on`]).
const FITTED: f64 = 1e-6;

/// The surface of one of `kinds` that one of `form`'s spans holds in its control circles
/// ([`AnalyticSupport::derive`]) and that all of `form` is proved to lie on ([`lies_on`]). A form
/// carried on keeps the spans it had, each an arc of equal end weights, and gets new ones of
/// unequal end weights beside them, so that it is no longer read as a whole.
///
/// # Errors
///
/// Those of the Bezier decomposition and of the proof; a cancellation.
fn kind_of_a_span(
    k: &Kernel,
    kinds: &[SupportKind],
    form: &BSplineSurface,
) -> Result<Option<Implicit>> {
    let Some(net) = form.gw_nurb() else {
        return Ok(None);
    };
    // The widest first: the shorter an arc, the more the rounding of its points moves the centre
    // and radius read off it, which the proof here can take and that of the next extension not. A
    // conic arc's middle weight squared over the product of its end weights is the squared cosine
    // of half its angle, however the weights are scaled.
    let short = |span: &Net| {
        let net = span.cpts();
        let w = |i: usize, j: usize| {
            let point = net.get(i).and_then(|row| row.get(j));
            point.map_or(f64::NAN, |c| c.w)
        };
        let u = w(1, 0) * w(1, 0) / (w(0, 0) * w(2, 0));
        let v = w(0, 1) * w(0, 1) / (w(0, 0) * w(0, 2));
        u.max(v)
    };
    let mut spans: Vec<Net> = decompose_to_bez(net)?.into_iter().flatten().collect();
    spans.sort_by(|a, b| short(a).total_cmp(&short(b)));
    for span in &spans {
        let span = BSplineSurface::from_gw_nurb(span);
        for &kind in kinds {
            let implicit = match AnalyticSupport::derive(k, kind, &span) {
                Ok(support) => support.implicit(),
                Err(e) if e.is_cancelled() => return Err(e),
                Err(_) => continue,
            };
            if lies_on(form, &implicit)? {
                return Ok(Some(implicit));
            }
        }
    }
    Ok(None)
}

/// A torus held as a B-spline without its label, or an offset surface of one, read off its form
/// ([`TorusForm::read`]): what a torus is once it was carried on by its own net
/// ([`Surface::extended_sides_keeping_parameters`]). A second extension then starts from a short span of unequal
/// end weights, whose parameters no torus label has, so the label cannot be put back
/// ([`AnalyticSupport::build`]); its points are still the torus's, and it is extended from them
/// as the torus is ([`TorusForm::extended`]).
#[derive(Debug, Clone, Copy)]
pub struct TorusForm {
    /// The torus the form is, proved on its net ([`lies_on`]).
    implicit: Implicit,
    centre: Vec3,
    axis: Vec3,
    major: f64,
    minor: f64,
    /// Whether the form's u runs round the axis, and its v round the tube.
    u_round: bool,
    /// The turn the form leaves open round the axis, radians.
    open: f64,
    /// The turn the form leaves open round the tube, radians.
    tube_left: f64,
}

impl TorusForm {
    /// The torus `s` is, where it is held as a B-spline (or is an offset surface of one) of
    /// rational quadratic spans of positive weights proved to be one ([`analytic_of`], exact, or by
    /// the numbers of one of its spans, [`kind_of_a_span`]).
    /// `None` for any other surface, a labelled torus too, and for a torus that meets its axis
    /// (its tube's circle passes over the axis there, and its turn is not read off the points'
    /// distance from it).
    ///
    /// Each span of such a form is an arc of less than half a turn, so the turn between two
    /// knots is the one its ends show; the sweeps are the sums over the spans, along the middle
    /// of the form's box.
    ///
    /// # Errors
    ///
    /// Those of making the form, of [`analytic_of`] and of the evaluations.
    ///
    /// [`analytic_of`]: crate::surface::recognise::analytic_of
    pub fn read(k: &Kernel, s: &Surface) -> Result<Option<Self>> {
        let mut carrier = s;
        while let SurfaceKind::OffsetSurface(o) = carrier.kind() {
            carrier = o.base_surface();
        }
        if !matches!(carrier.kind(), SurfaceKind::BSpline(_)) {
            return Ok(None);
        }
        let Some(form) = crate::blend::fillet_section::station::as_b_spline(k, carrier)? else {
            return Ok(None);
        };
        let Some(net) = form.gw_nurb() else {
            return Ok(None);
        };
        let arcs = net.degrees() == (2, 2)
            && net.is_rational()
            && net.cpts().iter().flatten().all(|c| c.w > 0.0);
        if !arcs {
            return Ok(None);
        }
        let within = |tol| crate::surface::recognise::analytic_of_form(k, &form, tol);
        // the strict reading first: a wider one takes the first fit inside it, whose numbers the
        // extension's proof need not take
        let implicit = if let Some(found) = within(0.0)? {
            found.implicit
        } else {
            // the numbers fitted to a form carried on can be a few last places off: a span the
            // first extension left as it was has them
            let near = within(FITTED)?
                .is_some_and(|found| matches!(found.implicit, Implicit::Torus { .. }));
            let read = if near {
                kind_of_a_span(k, &[SupportKind::Torus], &form)?
            } else {
                None
            };
            let Some(implicit) = read else {
                return Ok(None);
            };
            implicit
        };
        let Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        } = implicit
        else {
            return Ok(None);
        };
        if major.partial_cmp(&minor) != Some(core::cmp::Ordering::Greater) {
            return Ok(None);
        }
        let mut read = Self {
            implicit,
            centre,
            axis,
            major,
            minor,
            u_round: true,
            open: 0.0,
            tube_left: 0.0,
        };
        let (u, v) = (
            read.swept(&form, SurfParamType::U)?,
            read.swept(&form, SurfParamType::V)?,
        );
        // one direction turns about the axis and the other round the tube
        let (about, tube) = if u.0 > u.1 && v.1 > v.0 {
            (u.0, v.1)
        } else if v.0 > v.1 && u.1 > u.0 {
            read.u_round = false;
            (v.0, u.1)
        } else {
            return Ok(None);
        };
        read.open = (TURN - about).max(0.0);
        read.tube_left = (TURN - tube).max(0.0);
        Ok(Some(read))
    }

    /// How far `form` turns about the axis and round the tube, in radians, along `param` at the
    /// middle of the other direction.
    fn swept(&self, form: &BSplineSurface, param: SurfParamType) -> Result<(f64, f64)> {
        let frame = self.frame();
        let middle = knot_box(form)?.evaluate(0.5, 0.5);
        // the tube's own plane: along the radius from its centre, and along the axis
        let section = |x: Vec3| {
            (
                radial(&frame, x).length() - self.major,
                self.axis.dot(x - self.centre),
            )
        };
        let (mut about, mut tube) = (0.0_f64, 0.0_f64);
        let mut before: Option<Vec3> = None;
        for t in form.knots(param, None)?.0 {
            let x = form.evaluate_point(if param == SurfParamType::U {
                Point2::new(t, middle.y)
            } else {
                Point2::new(middle.x, t)
            })?;
            if let Some(from) = before {
                about += turn_about_axis(&frame, from, x);
                let ((a0, b0), (a1, b1)) = (section(from), section(x));
                tube += det::atan2(a0 * b1 - b0 * a1, a0 * a1 + b0 * b1);
            }
            before = Some(x);
        }
        Ok((about.abs(), tube.abs()))
    }

    /// The sides `asked` of `s` extended Natural as [`Self::extended`] does, but with the ends
    /// round the tube and round the axis apart ([`Keeping::ends_apart`]), as a labelled torus's
    /// are: a torus carried on once has lost its label, and its next side is to reach as far.
    ///
    /// # Errors
    ///
    /// As [`Self::extended`].
    pub(super) fn extended_apart(
        &self,
        k: &Kernel,
        s: &Surface,
        asked: &[BoxSide],
        distance: f64,
    ) -> Result<ExtendedSides> {
        let frame = Frame {
            tube_left: APART * self.tube_left,
            ends_apart: true,
            ..self.frame()
        };
        self.extended_in(k, s, asked, distance, frame)
    }

    /// `s`, the B-spline this was read off, continued Natural past its side `side` round the tube by
    /// just `distance` along the tube's circle, which is that all along the side: by its last arc as
    /// far as that goes well, and farther by new arcs of the torus ([`tube_side_on`]). `None` for a
    /// distance below the side's resolution.
    ///
    /// # Errors
    ///
    /// [`ExtendRefusal::OverATurn`] for a distance that takes all of the turn the tube leaves open,
    /// naming it; invalid input for a side round the axis; else as [`Self::extended`].
    pub(crate) fn moved_round_the_tube(
        &self,
        k: &Kernel,
        s: &Surface,
        side: BoxSide,
        distance: f64,
    ) -> Result<Option<Surface>> {
        if self.round_the_axis(side) {
            return Err(SolidError::invalid_input(
                OP,
                "a side round the torus's axis, not round its tube",
            ));
        }
        if distance >= self.tube_open_length() {
            return Err(refused(
                ExtendRefusal::OverATurn,
                Some(self.tube_open_length()),
            ));
        }
        let frame = Frame {
            arcs_on: true,
            ..self.frame()
        };
        let made = self.extended_in(k, s, &[side], distance, frame)?;
        Ok(made
            .sides
            .iter()
            .any(|done| matches!(done, SideExtension::Extended(_)))
            .then_some(made.surface))
    }

    /// The torus's axis and what its form leaves open.
    fn frame(&self) -> Frame {
        Frame {
            origin: self.centre,
            axis: self.axis,
            apex: None,
            size: self.major + self.minor,
            quarter: 0.25 * self.open,
            tube_left: self.tube_left,
            ends_apart: false,
            arcs_on: false,
            u_round: None,
        }
    }

    /// Whether `side` of the form runs on round the axis, not round the tube.
    #[must_use]
    pub fn round_the_axis(&self, side: BoxSide) -> bool {
        side.is_u() == self.u_round
    }

    /// The radius of the tube.
    #[must_use]
    pub fn minor(&self) -> f64 {
        self.minor
    }

    /// The length the tube leaves open, along its circle.
    #[must_use]
    pub fn tube_open_length(&self) -> f64 {
        self.minor * self.tube_left
    }

    /// `s`, the surface this was read off (or that one with other sides extended by this), with
    /// its sides `asked` extended `distance` as a labelled torus's are, Natural and keeping its
    /// parameters ([`Surface::extended_sides_keeping_parameters`]): the new points are the
    /// torus's own, whatever the surface was carried on by before, round the axis up to a
    /// quarter of the turn left open, and round the tube up to all of it.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a distance not finite and positive or a surface with no B-spline form;
    /// [`SolidError::ExtendRefused`] as for a labelled torus.
    pub fn extended(
        &self,
        k: &Kernel,
        s: &Surface,
        asked: &[BoxSide],
        distance: f64,
    ) -> Result<Surface> {
        Ok(self
            .extended_in(k, s, asked, distance, self.frame())?
            .surface)
    }

    /// [`Self::extended`] in `frame`, with what was done at each side.
    fn extended_in(
        &self,
        k: &Kernel,
        s: &Surface,
        asked: &[BoxSide],
        distance: f64,
        frame: Frame,
    ) -> Result<ExtendedSides> {
        if !(distance.is_finite() && distance > 0.0) {
            return Err(SolidError::invalid_input(
                OP,
                "the distance is not finite and positive",
            ));
        }
        let mut grown = ExtendedSides {
            surface: s.copy(k)?,
            sides: [SideExtension::NotAsked; 4],
            source: 0.0,
            extension: 0.0,
        };
        // round the tube first, as a labelled torus is carried on (`along` says how the asked
        // sides run: an unlabelled form's cannot be read off its kind)
        for (about, left, along) in [
            (
                false,
                self.tube_left,
                Iso::Tube {
                    major: self.major,
                    minor: self.minor,
                },
            ),
            (true, self.open, Iso::Parallel),
        ] {
            let sides: Vec<BoxSide> = asked
                .iter()
                .copied()
                .filter(|&side| self.round_the_axis(side) == about)
                .collect();
            if sides.is_empty() || left <= 0.0 {
                continue;
            }
            let mut offsets = Vec::new();
            let mut carrier = &grown.surface;
            while let SurfaceKind::OffsetSurface(o) = carrier.kind() {
                offsets.push(o.offset_distance());
                carrier = o.base_surface();
            }
            let form = crate::blend::fillet_section::station::as_b_spline(k, carrier)?
                .ok_or_else(|| SolidError::invalid_input(OP, "the surface has no B-spline form"))?
                .into_owned();
            let next = extended_on(
                k,
                &grown.surface,
                (carrier, &offsets),
                form,
                (self.implicit, frame, Some(along)),
                (self.open, &[]),
                (&sides, distance),
            )?;
            for (done, by) in grown.sides.iter_mut().zip(next.sides) {
                if by != SideExtension::NotAsked {
                    *done = by;
                }
            }
            grown.extension = grown.extension.max(next.extension);
            grown.surface = next.surface;
        }
        Ok(grown)
    }
}

/// A cylinder or cone held as a B-spline without its label, or an offset surface of one, read off
/// its form ([`ConeForm::read`]): what one is once it was carried on by its own net, as a
/// [`TorusForm`] is a torus. Carried on again as any B-spline it would run on straight round its
/// axis (solidcraft#41831); it is extended from its definition instead ([`ConeForm::extended`]).
#[derive(Debug, Clone, Copy)]
pub struct ConeForm {
    /// The cylinder or cone the form is, proved on its net ([`lies_on`]).
    implicit: Implicit,
    origin: Vec3,
    axis: Vec3,
    apex: Option<Vec3>,
    /// Whether the form's u runs round the axis, and its v along the rulings.
    u_round: bool,
    /// The turn the form leaves open round the axis, radians.
    open: f64,
}

impl ConeForm {
    /// The cylinder or cone `s` is, where it is held as a B-spline (or is an offset surface of one)
    /// of rational quadratic spans of positive weights round it and straight ones along it, proved
    /// to be one ([`analytic_of`], exact, or by the numbers of one of its spans,
    /// [`kind_of_a_span`]). `None` for any other surface, one with its label too.
    ///
    /// # Errors
    ///
    /// Those of making the form, of [`analytic_of`] and of the evaluations.
    ///
    /// [`analytic_of`]: crate::surface::recognise::analytic_of
    pub fn read(k: &Kernel, s: &Surface) -> Result<Option<Self>> {
        let mut carrier = s;
        while let SurfaceKind::OffsetSurface(o) = carrier.kind() {
            carrier = o.base_surface();
        }
        if !matches!(carrier.kind(), SurfaceKind::BSpline(_)) {
            return Ok(None);
        }
        let Some(form) = crate::blend::fillet_section::station::as_b_spline(k, carrier)? else {
            return Ok(None);
        };
        let Some(net) = form.gw_nurb() else {
            return Ok(None);
        };
        let u_round = match net.degrees() {
            (2, 1) => true,
            (1, 2) => false,
            _ => return Ok(None),
        };
        if !(net.is_rational() && net.cpts().iter().flatten().all(|c| c.w > 0.0)) {
            return Ok(None);
        }
        let found =
            crate::surface::recognise::analytic_of_form(k, &form, 0.0)?.map(|found| found.implicit);
        let found = match found {
            Some(found) => Some(found),
            None => kind_of_a_span(k, &[SupportKind::Cylinder, SupportKind::Cone], &form)?,
        };
        let Some(
            implicit @ Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            },
        ) = found
        else {
            return Ok(None);
        };
        let mut read = Self {
            implicit,
            origin,
            axis,
            apex: (tan_angle != 0.0).then(|| origin + axis * (-radius / tan_angle)),
            u_round,
            open: 0.0,
        };
        // each span is an arc of less than half a turn, so the turn between two knots is the one
        // its ends show
        let (frame, middle) = (read.frame(), knot_box(&form)?.evaluate(0.5, 0.5));
        let param = if u_round {
            SurfParamType::U
        } else {
            SurfParamType::V
        };
        let mut about = 0.0_f64;
        let mut before: Option<Vec3> = None;
        for t in form.knots(param, None)?.0 {
            let x = form.evaluate_point(if u_round {
                Point2::new(t, middle.y)
            } else {
                Point2::new(middle.x, t)
            })?;
            if let Some(from) = before.replace(x) {
                about += turn_about_axis(&frame, from, x);
            }
        }
        read.open = (TURN - about.abs()).max(0.0);
        Ok(Some(read))
    }

    /// The axis and what the form leaves open round it.
    fn frame(&self) -> Frame {
        Frame {
            origin: self.origin,
            axis: self.axis,
            apex: self.apex,
            size: 0.0,
            quarter: 0.25 * self.open,
            tube_left: 0.0,
            ends_apart: false,
            arcs_on: false,
            u_round: Some(self.u_round),
        }
    }

    /// The cylinder or cone.
    #[must_use]
    pub fn implicit(&self) -> Implicit {
        self.implicit
    }

    /// `s`, the surface this was read off, with its sides `asked` extended `distance` as a labelled
    /// cylinder's or cone's are, keeping its parameters, and round its axis far enough to hold
    /// `runs` ([`Surface::extended_sides_to_hold`]): the new points are the cone's own.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a distance not finite and positive or a surface with no B-spline form;
    /// [`SolidError::ExtendRefused`] as for a labelled one.
    pub fn extended(
        &self,
        k: &Kernel,
        s: &Surface,
        asked: &[BoxSide],
        distance: f64,
        runs: &[AxisRun],
    ) -> Result<ExtendedSides> {
        if !(distance.is_finite() && distance > 0.0) {
            return Err(SolidError::invalid_input(
                OP,
                "the distance is not finite and positive",
            ));
        }
        let mut offsets = Vec::new();
        let mut carrier = s;
        while let SurfaceKind::OffsetSurface(o) = carrier.kind() {
            offsets.push(o.offset_distance());
            carrier = o.base_surface();
        }
        let form = crate::blend::fillet_section::station::as_b_spline(k, carrier)?
            .ok_or_else(|| SolidError::invalid_input(OP, "the surface has no B-spline form"))?
            .into_owned();
        extended_on(
            k,
            s,
            (carrier, &offsets),
            form,
            (self.implicit, self.frame(), Some(Iso::Ruling)),
            (self.open, runs),
            (asked, distance),
        )
    }
}

/// `s` with its carrier's `form` (the carrier `s` is under its `offsets`, outermost first)
/// extended past the sides `asked` by `distance` on `implicit` in `frame`, the turn `open`
/// left round the axis and the `runs` round it to hold, along its generator as `along` says;
/// with no `along`, only the sides round the axis, the others left
/// [`SideExtension::NotAsked`].
fn extended_on(
    k: &Kernel,
    s: &Surface,
    (carrier, offsets): (&Surface, &[f64]),
    form: BSplineSurface,
    (implicit, frame, along): (Implicit, Frame, Option<Iso>),
    (open, runs): (f64, &[AxisRun]),
    (asked, distance): (&[BoxSide], f64),
) -> Result<ExtendedSides> {
    // the size of the net's points from the origin, for the rounding of the closed forms
    let net0 = form.gw_nurb().ok_or_else(|| {
        SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the carrier's form has no NURB, though it was proved on its implicit surface (`AnalyticSupport::check`, or `lies_on` for a revolution) by reading its NURB",
            },
        )
    })?;
    let mut size = frame.size;
    for c in net0.cpts().iter().flatten() {
        let w = if c.w == NOW { 1.0 } else { c.w };
        size = size.max(c.x.abs().max(c.y.abs()).max(c.z.abs()) / w.abs());
    }
    let o = frame.origin;
    let frame = Frame {
        size: size + o.x.abs().max(o.y.abs()).max(o.z.abs()),
        ..frame
    };
    let dom_src = carrier.natural_uv_domain_with_nurb(k)?;
    let turns = turn_reaches(&form, carrier, &frame, open, distance, runs)?;
    let mut cur = form;
    let mut sides = [SideExtension::NotAsked; 4];
    let mut extension = 0.0_f64;
    for ((&side, done), turn) in BoxSide::ALL.iter().zip(sides.iter_mut()).zip(turns) {
        let round = frame.round_the_axis(carrier, side);
        if !asked.contains(&side) || along.is_none() && !round {
            continue;
        }
        let param = if side.is_u() {
            SurfParamType::U
        } else {
            SurfParamType::V
        };
        if carrier.is_closed(k, &dom_src, param, None, false)?.0 {
            *done = SideExtension::Closed;
            continue;
        }
        if carrier.side_diameter(k, &dom_src, side)?.lower <= 0.0 {
            *done = SideExtension::Collapsed;
            continue;
        }
        if matches!(implicit, Implicit::Plane { .. })
            && side.at(&dom_src).abs() >= INFINITE_PARAMETER
        {
            *done = SideExtension::Unbounded;
            continue;
        }
        let iso = match along {
            _ if round => {
                // (a turn not proved open, NaN too, is closed)
                if open.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
                    *done = SideExtension::Closed;
                    continue;
                }
                Iso::Parallel
            }
            Some(along) => along,
            None => continue,
        };
        let far = if frame.ends_apart && runs.is_empty() && matches!(iso, Iso::Parallel) {
            apart_reach(&cur, side, &frame, &implicit, open, distance)?
        } else {
            None
        };
        let grown = match (iso, far.map_or(turn, TurnReach::Apart)) {
            (Iso::Tube { .. }, _) if frame.arcs_on => {
                tube_side_on(&cur, side, &frame, iso, &implicit, distance)?
            }
            (Iso::Parallel, TurnReach::Apart(turn)) => {
                Some(turn_apart(&cur, side, &frame, &implicit, turn, distance)?)
            }
            (Iso::Parallel, TurnReach::Past(turn)) => {
                Some(turn_side(&cur, side, &frame, turn, distance)?)
            }
            (_, TurnReach::UpTo(most) | TurnReach::Past(most) | TurnReach::Apart(most)) => {
                extend_side(&cur, side, &frame, (iso, most), &implicit, distance)?
            }
        };
        let Some((grown, across, capped, bound)) = grown else {
            *done = SideExtension::Unchanged;
            continue;
        };
        cur = grown;
        extension = extension.max(bound);
        *done = if capped {
            SideExtension::UpToLimit(across)
        } else {
            SideExtension::Extended(across)
        };
    }
    // no side extendable (each closed, collapsed or unbounded): the source itself, as
    // [`Surface::extended_sides`] leaves it. A side left `Unchanged` is extendable, its reach
    // below its resolution: the result is the form continued by nothing, the same B-spline
    // family as a reach one least step longer (a plane kept as itself here takes the shell
    // offset's plane branches, which the form does not).
    if !sides.iter().any(|x| {
        matches!(
            x,
            SideExtension::Extended(_) | SideExtension::UpToLimit(_) | SideExtension::Unchanged
        )
    }) {
        return Ok(ExtendedSides {
            surface: s.copy(k)?,
            sides,
            source: 0.0,
            extension,
        });
    }
    if !lies_on(&cur, &implicit)? {
        return Err(refused(ExtendRefusal::NotExact, None));
    }
    let mut surface = carrier.carry_round_on_continuation(Surface::from(cur));
    for &d in offsets.iter().rev() {
        surface = Surface::from(OffsetSurface::new(k, d, surface, true, SS_UNKNOWN)?);
    }
    Ok(ExtendedSides {
        surface,
        sides,
        source: 0.0,
        extension,
    })
}

/// How far `side` of `form` round the axis turns for a caller that keeps the two ends apart
/// ([`Keeping::ends_apart`]): `distance` along the least of the circles its points turn on
/// ([`least_circle`]), no farther than [`APART`] of the turn `open`. A point that far across the
/// surface from the side turns no farther about the axis. The distance measured at the side's
/// middle, up to a quarter of `open`, falls short on the circles nearer the axis. `None` where that
/// quarter holds the turn: the side is extended as it always is.
fn apart_reach(
    form: &BSplineSurface,
    side: BoxSide,
    f: &Frame,
    implicit: &Implicit,
    open: f64,
    distance: f64,
) -> Result<Option<f64>> {
    let least = least_circle(form, side, f, implicit)?;
    // (a side that ends on the axis asks for all it may have)
    let turn = if least > 0.0 {
        (distance / least).min(APART * open)
    } else {
        APART * open
    };
    Ok((turn > f.quarter).then_some(turn))
}

/// The radius of the least circle about the axis that a point of `side` of `form`, a side round the
/// axis, is on; 0 for one that crosses the axis.
///
/// Such a side is a generator of `implicit`: a ruling, or an arc of a sphere's meridian or of a
/// torus's tube. Its distance from the axis is least at one of its ends, but for a tube's arc over the
/// tube's inner equator, where it is the major radius less the minor one. (On a torus whose tube
/// crosses the axis, that is past the axis, which no arc on one side of it reaches.)
fn least_circle(
    form: &BSplineSurface,
    side: BoxSide,
    f: &Frame,
    implicit: &Implicit,
) -> Result<f64> {
    let dom = knot_box(form)?;
    let at = |t: f64| form.evaluate_point(side.point(&dom, t));
    let [start, middle, end] = [at(0.0)?, at(0.5)?, at(1.0)?];
    let out = radial(f, start);
    if [middle, end]
        .into_iter()
        .any(|x| radial(f, x).dot(out) <= 0.0)
    {
        return Ok(0.0);
    }
    let ends = out.length().min(radial(f, end).length());
    let Implicit::Torus { major, minor, .. } = *implicit else {
        return Ok(ends);
    };
    if major <= minor {
        return Ok(ends);
    }
    // how far round the tube from the start, one way: the arc goes that way or the other, as its
    // middle says, and over the inner equator if that lies on the same side of the end
    let round = |x: Vec3| det::atan2(f.axis.dot(x - f.origin), radial(f, x).length() - major);
    let from = round(start);
    let past = |angle: f64| (angle - from).rem_euclid(TURN);
    let to = past(round(end));
    let over = (past(PI) < to) == (past(round(middle)) < to);
    Ok(if over { ends.min(major - minor) } else { ends })
}

/// The unit vector along `v`; `None` where it has no direction (each caller says why).
fn unit(v: Vec3) -> Option<Vec3> {
    let l = v.length();
    if l.is_nan() || l <= 0.0 {
        return None;
    }
    Some(v * (1.0 / l))
}

/// A point the circle's construction turns about the axis is on the axis.
fn on_axis() -> SolidError {
    SolidError::surface(OP, SurfaceFailure::PointOnAxis)
}

/// `x`'s part normal to the axis.
fn radial(f: &Frame, x: Vec3) -> Vec3 {
    let d = x - f.origin;
    d - f.axis * f.axis.dot(d)
}

/// The angle between `a` and `b`, in radians.
fn angle(a: Vec3, b: Vec3) -> f64 {
    det::atan2(a.cross(b).length(), a.dot(b))
}

/// The circle an iso runs (its centre, its plane's normal and its radius) through `x0`;
/// `None` for a ruling.
fn circle(f: &Frame, iso: Iso, x0: Vec3) -> Result<Option<(Vec3, Vec3, f64)>> {
    let d = x0 - f.origin;
    Ok(match iso {
        Iso::Parallel => {
            let centre = f.origin + f.axis * f.axis.dot(d);
            Some((centre, f.axis, (x0 - centre).length()))
        }
        // a point at a pole (on the axis) has no meridian plane
        Iso::Meridian { radius } => {
            Some((f.origin, unit(f.axis.cross(d)).ok_or_else(on_axis)?, radius))
        }
        // nor a point on the axis a tube's circle
        Iso::Tube { major, minor } => {
            let centre = f.origin + unit(radial(f, x0)).ok_or_else(on_axis)? * major;
            Some((centre, unit(f.axis.cross(d)).ok_or_else(on_axis)?, minor))
        }
        Iso::Ruling => None,
    })
}

/// The length along the iso from `x0` to `x1`, in closed form, the way round that continues
/// the source's iso outward: from its far end `x_far` through its halfway point `x_half` to
/// `x0` (`ball::source_iso`; the extension's own points are too close at the least step to
/// say the sense).
fn length(f: &Frame, iso: Iso, (x_far, x_half): (Vec3, Vec3), x0: Vec3, x1: Vec3) -> Result<f64> {
    let Some((centre, n, radius)) = circle(f, iso, x0)? else {
        return Ok((x1 - x0).length());
    };
    // the swept angle, the way round the source's iso turns
    let n = if (x_half - x_far).cross(x0 - x_half).dot(n) < 0.0 {
        n * -1.0
    } else {
        n
    };
    let (u0, u1) = (x0 - centre, x1 - centre);
    let mut phi = det::atan2(u0.cross(u1).dot(n), u0.dot(u1));
    if phi < 0.0 {
        phi += TURN;
    }
    Ok(radius * phi)
}

/// The widened analytic path measures the distance in the side's own frame, from the
/// STEP parameters the construction widened: the closed-form radius and arc keep the
/// result the same at any position. The parameters come through the polar converters, so
/// their own rounding is in the angle and radius bounds, and a conversion that could only
/// be solved numerically is refused as not exact.
pub(super) fn widened_across(
    k: &Kernel,
    (source, source_dom, source_side): (&Surface, &crate::geom::extent2d::Extent2d, BoxSide),
    (s, dom, side): (&Surface, &crate::geom::extent2d::Extent2d, BoxSide),
) -> Result<Across> {
    let support = AnalyticSupport::check(k, s)?;
    let form = crate::blend::fillet_section::station::as_b_spline(k, s)?.ok_or_else(|| {
        SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the surface has no B-spline form, though `AnalyticSupport::check` just made the same form of it and proved it on its kind",
            },
        )
    })?;
    let middle = side.point(dom, 0.5);
    let end = side.at(&knot_box(&form)?);
    let to = if side.is_u() {
        Point2::new(end, middle.y)
    } else {
        Point2::new(middle.x, end)
    };
    let from = source_side.point(source_dom, 0.5);
    let parallel = round_the_axis(s, side) == Some(true);
    // a straight iso (a cone's ruling, a plane) is its chord, on the form
    let circular = match support.implicit() {
        Implicit::Cone { .. } => parallel,
        Implicit::Sphere { .. } | Implicit::Torus { .. } => true,
        Implicit::Plane { .. } => false,
    };
    if !circular {
        return Ok(super::measure::across(super::measure::chord(
            &form, middle, to,
        )?));
    }
    let (a, a_exact) = source.convert_uv_from_nurbs_to_step_exact(k, from)?;
    let (b, b_exact) = s.convert_uv_from_nurbs_to_step_exact(k, to)?;
    // A numerical inverse is no closed form: its angle is not bounded by the conversion's
    // rounding, so the distance across cannot be certified here.
    if !(a_exact && b_exact) {
        return Err(super::not_exact(None));
    }
    // The polar converters' own rounding, in degrees: it scales with the angles converted
    // (up to a turn), so it is taken from both ends rather than from the difference alone.
    let conv_x = gamma(8) * (a.x.abs() + b.x.abs());
    let conv_y = gamma(8) * (a.y.abs() + b.y.abs());
    let (radius, radius_err, delta, conv) = match support.implicit() {
        Implicit::Cone {
            radius, tan_angle, ..
        } => {
            let term = tan_angle * a.y;
            let r = radius + term;
            (
                r,
                gamma(4) * (radius.abs() + term.abs()) + tan_angle.abs() * conv_y.to_radians(),
                b.x - a.x,
                conv_x,
            )
        }
        Implicit::Sphere { radius, .. } => {
            if parallel {
                let latitude = a.y.to_radians();
                let r = radius * det::cos(latitude);
                (
                    r,
                    gamma(8) * radius * (1.0 + latitude.abs())
                        + radius * det::sin(latitude).abs() * conv_y.to_radians(),
                    b.x - a.x,
                    conv_x,
                )
            } else {
                (radius, 0.0, b.y - a.y, conv_y)
            }
        }
        Implicit::Torus { major, minor, .. } => {
            if parallel {
                let latitude = a.y.to_radians();
                let term = minor * det::cos(latitude);
                (
                    major + term,
                    gamma(12) * (major.abs() + minor * (1.0 + latitude.abs()))
                        + minor * det::sin(latitude).abs() * conv_y.to_radians(),
                    b.x - a.x,
                    conv_x,
                )
            } else {
                (minor, 0.0, b.y - a.y, conv_y)
            }
        }
        Implicit::Plane { .. } => {
            return Ok(super::measure::across(super::measure::chord(
                &form, middle, to,
            )?));
        }
    };
    let angle = delta.to_radians().abs();
    let angle_err = gamma(4) * angle + conv.to_radians();
    Ok(super::measure::across(super::measure::circle_from_angle(
        (radius, radius_err),
        (angle, angle_err),
    )?))
}

/// How far a side round the axis turns on, radians.
#[derive(Debug, Clone, Copy)]
enum TurnReach {
    /// The distance asked, no farther than this turn.
    UpTo(f64),
    /// This turn, whatever the distance asked: past the side's runs.
    Past(f64),
    /// This turn, whatever the distance asked, for a caller that keeps the ends apart
    /// ([`turn_apart`]).
    Apart(f64),
}

/// The signed turn about the frame's axis from `a` to `b`, the short way: in `(-PI, PI]`.
fn turn_about_axis(f: &Frame, a: Vec3, b: Vec3) -> f64 {
    let (a, b) = (radial(f, a), radial(f, b));
    det::atan2(f.axis.dot(a.cross(b)), a.dot(b))
}

/// How far each side of `form` round the axis turns (module docs, **Runs**), in
/// [`BoxSide::ALL`]'s order: a quarter of the turn `open` the source leaves, unless a run ends
/// past the turn a side gets so (the `distance` asked, or that quarter). Then, with `a_i` the
/// turn the runs take past side `i` and `left = open - a_0 - a_1`, side `i` turns
/// `a_i + left / 4`: past every run, and the two sides together `left / 2` short of lapping.
///
/// # Errors
/// [`ExtendRefusal::OverATurn`] where the runs leave nothing open, naming the arc left open by
/// the source at the side's middle; those of the evaluations.
fn turn_reaches(
    form: &BSplineSurface,
    carrier: &Surface,
    f: &Frame,
    open: f64,
    distance: f64,
    runs: &[AxisRun],
) -> Result<[TurnReach; 4]> {
    let plain = TurnReach::UpTo(f.quarter);
    if runs.is_empty() || open.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return Ok([plain; 4]);
    }
    let dom = knot_box(form)?;
    // the turn the runs take past each side, and whether one ends past the side's plain reach
    let mut taken = [0.0_f64; 4];
    let (mut past, mut radius) = (false, 0.0_f64);
    for (&side, taken) in BoxSide::ALL.iter().zip(&mut taken) {
        if !f.round_the_axis(carrier, side) {
            continue;
        }
        let (at, out) = side_outward(form, &dom, side, f)?;
        let rho = radial(f, at).length();
        radius = radius.max(rho);
        for run in runs {
            // from the run's start on to the side: within the source's own sweep, so a turn
            // back of more than half the open one is that sweep the long way round
            let mut to_side = out * turn_about_axis(f, run.from, at);
            if to_side < -0.5 * open {
                to_side += TURN;
            }
            // (a point on the axis, a pole, is on every turn about it)
            let about = radial(f, run.to).length();
            let beyond = if about > 0.0 { run.beyond / about } else { 0.0 };
            let turn = out * turn_about_axis(f, run.from, run.to) + beyond - to_side;
            *taken = taken.max(turn);
            past = past || turn > 0.0 && turn * rho >= distance.min(rho * f.quarter);
        }
    }
    if !past {
        return Ok([plain; 4]);
    }
    let left = open - taken.iter().sum::<f64>();
    if left.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return Err(refused(ExtendRefusal::OverATurn, Some(open * radius)));
    }
    Ok(taken.map(|taken| {
        let turn = taken + 0.25 * left;
        if taken > 0.0 {
            TurnReach::Past(turn)
        } else {
            TurnReach::UpTo(turn)
        }
    }))
}

/// The middle point of `side` of `form` (its knot box `dom`), a side round the axis, and the
/// sense in which the surface turns on outward there: `1` about the frame's axis, `-1` against
/// it.
fn side_outward(
    form: &BSplineSurface,
    dom: &crate::geom::extent2d::Extent2d,
    side: BoxSide,
    f: &Frame,
) -> Result<(Vec3, f64)> {
    let middle = side.point(dom, 0.5);
    let at = form.evaluate_point(middle)?;
    let (far, half) = source_iso(form, dom, side, middle)?;
    let about = (half - far).cross(at - half).dot(f.axis);
    Ok((at, if about < 0.0 { -1.0 } else { 1.0 }))
}

/// The points of `net` as slices across `side`, and its knots there, both from the far side on to
/// this one.
fn outward(net: &Net, side: BoxSide) -> (Vec<Vec<CPoint>>, Vec<f64>) {
    let mut slices = net.cpts();
    let mut knots = if side.is_u() {
        net.u_knots()
    } else {
        net.v_knots()
    }
    .to_vec();
    if !side.is_u() {
        slices = transposed(&slices);
    }
    if !side.is_high() {
        slices.reverse();
        knots.reverse();
    }
    (slices, knots)
}

/// `net` carried on past `side` by `arcs` arcs, each a rational quadratic span `span` of the
/// parameter long: `slices` and `knots` are the net's ([`outward`]), `rows` the points past the side
/// along each row, joined at knots of full multiplicity.
///
/// # Errors
/// [`ExtendRefusal::NotExact`] where the new knots are too close to keep; those of the net.
fn with_arcs(
    net: &Net,
    side: BoxSide,
    (mut slices, mut knots): (Vec<Vec<CPoint>>, Vec<f64>),
    rows: &[Vec<CPoint>],
    (arcs, span): (u32, f64),
) -> Result<Net> {
    let (p, q) = net.degrees();
    let (is_u, high) = (side.is_u(), side.is_high());
    let end = knots.last().copied().ok_or_else(super::op_err)?;
    let span = if high { span } else { -span };
    slices.extend(transposed(rows));
    // the clamped end holds its knot once more than an interior joint
    knots.pop();
    for n in 1..=arcs {
        let knot = end + span * f64::from(n);
        knots.extend([knot, knot]);
    }
    knots.extend(knots.last().copied());
    if !high {
        slices.reverse();
        knots.reverse();
    }
    if !is_u {
        slices = transposed(&slices);
    }
    if !super::knot_fixup_preserves(&knots) {
        return Err(refused(ExtendRefusal::NotExact, None));
    }
    let (u_knots, v_knots) = if is_u {
        (knots, net.v_knots().to_vec())
    } else {
        (net.u_knots().to_vec(), knots)
    };
    let grown = Net::new(slices, p, q, u_knots, v_knots)?;
    if !keeps(net, &grown, side)? {
        return Err(SolidError::port_invariant(
            OP,
            "the extension moved the source's net",
        ));
    }
    Ok(grown)
}

/// `cur` turned on round the axis past `side` by `turn` radians, in equal arcs of a quarter turn
/// at most, each a rational quadratic span of the analytic's own rows: the result, its length
/// across the side, whether that is less than the `distance` asked, and its construction bound.
///
/// The source's one conic continued Natural ([`extend_side`]) reaches its parameter's infinity
/// short of half a turn, and is ill-conditioned well before, so it cannot hold every run. Here
/// each arc is a new span ([`arc_spans`]), joined at a knot of full multiplicity as the source's
/// own arcs are, the parameter's speed kept over the joint. A point of an arc is the joint's,
/// turned about the axis: on the analytic to one evaluation's rounding.
///
/// # Errors
/// `Unsupported` where the rows round the axis are not rational quadratic arcs;
/// [`ExtendRefusal::NotExact`] where the parameter has no speed at the side or the new knots are
/// too close to keep; `SM_ERR` where every row ends on the axis.
fn turn_side(
    cur: &BSplineSurface,
    side: BoxSide,
    f: &Frame,
    turn: f64,
    distance: f64,
) -> Result<(BSplineSurface, Across, bool, f64)> {
    let unsupported = SolidError::Unsupported {
        operation: OP,
        reason: "a form round its axis not of rational quadratic arcs",
    };
    let Some(net) = cur.gw_nurb() else {
        return Err(unsupported);
    };
    let (p, q) = net.degrees();
    if !net.is_rational() || (if side.is_u() { p } else { q }) != 2 {
        return Err(unsupported);
    }
    let (slices, knots) = outward(net, side);
    let ([.., inner, joint], [.., before, end, _, _]) = (slices.as_slice(), knots.as_slice())
    else {
        return Err(unsupported);
    };
    let point = |c: &CPoint| Vec3::new(c.x / c.w, c.y / c.w, c.z / c.w);
    // every row turns alike: the parameter's speed is read off the row farthest from the axis
    let (mut rho, mut speed) = (0.0_f64, 0.0_f64);
    for (c, i) in joint.iter().zip(inner) {
        let r = radial(f, point(c)).length();
        if r > rho {
            rho = r;
            speed = 2.0 * (i.w / c.w) * (point(c) - point(i)).length() / (end - before).abs();
        }
    }
    if rho.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return Err(on_axis());
    }
    let (at, out) = side_outward(cur, &knot_box(cur)?, side, f)?;
    // (the turn is less than a full one, so four arcs are the most)
    let arcs = (1..4_u32)
        .find(|&n| turn <= f64::from(n) * FRAC_PI_2)
        .unwrap_or(4);
    let arc = turn / f64::from(arcs);
    // an arc's own speed at its ends is `2 rho sin(arc / 2)` over its parameter length
    let span = 2.0 * rho * det::sin(0.5 * arc) / speed;
    let rows: Vec<Vec<CPoint>> = joint
        .iter()
        .map(|c| {
            let from = WeightedPoint {
                p: point(c),
                w: c.w,
            };
            arc_spans(from, f.origin, f.axis * out, arcs as usize, arc)
                .into_iter()
                .map(|WeightedPoint { p, w }| CPoint::new(p.x * w, p.y * w, p.z * w, w))
                .collect()
        })
        .collect();
    let grown = with_arcs(net, side, (slices, knots), &rows, (arcs, span))?;
    let length = radial(f, at).length() * turn;
    let rounding = gamma(64) * (length + f.size);
    let across = Across {
        enclosure: Bracket {
            lower: (length - rounding).max(0.0),
            upper: length + rounding,
        },
        truncation: 0.0,
        rounding,
        converged: true,
        resolution: 0.0,
    };
    let capped = length < distance;
    Ok((
        BSplineSurface::from_gw_nurb(&grown),
        across,
        capped,
        rounding,
    ))
}

/// `cur` turned on past `side` round the axis by `turn` for a caller that keeps the two ends apart
/// ([`apart_reach`]), more than a quarter of the turn left open and less than half of it: the first
/// half of `turn` by the source's own arcs carried on ([`extend_side`]), the rest by arcs
/// ([`turn_side`]), as the source's own conic does not hold it all.
///
/// The surface so runs on across the old side as the same polynomial, as it does within that
/// quarter. An arc that began at the side itself would meet the source there with its second
/// derivatives jumping, and the geodesics that move the side start on it: one whose start comes back
/// a rounding short of the side would be read off the source's side of the jump, and not settle
/// (#37079). Farther out a geodesic crosses the joint on its way, where it is cut at it.
///
/// # Errors
/// As [`extend_side`] and [`turn_side`].
fn turn_apart(
    cur: &BSplineSurface,
    side: BoxSide,
    f: &Frame,
    implicit: &Implicit,
    turn: f64,
    distance: f64,
) -> Result<(BSplineSurface, Across, bool, f64)> {
    let half = 0.5 * turn;
    // as far as the turn says, whatever the distance
    let own = extend_side(cur, side, f, (Iso::Parallel, half), implicit, f64::INFINITY)?;
    let Some((own, near, _, bound)) = own else {
        // half the turn is below the side's resolution
        return turn_side(cur, side, f, turn, distance);
    };
    let (grown, far, _, rounding) = turn_side(&own, side, f, half, distance)?;
    let across = Across {
        enclosure: Bracket {
            lower: near.enclosure.lower + far.enclosure.lower,
            upper: near.enclosure.upper + far.enclosure.upper,
        },
        truncation: near.truncation + far.truncation,
        rounding: near.rounding + far.rounding,
        converged: near.converged && far.converged,
        resolution: near.resolution.max(far.resolution),
    };
    let capped = across.enclosure.upper < distance;
    Ok((grown, across, capped, bound.max(rounding)))
}

/// How far past `side` round the tube the last arc of `cur` there (of `source`, the form's rows at
/// that side) gets as its parameter runs to infinity, in radians.
///
/// The arc, of angle `a` and end weights `w0` and `w2`, is a conic whose parameter `t` (0 to 1 over
/// it) is at the angle `p` from its middle with `tan(p / 2) = tan(a / 4) (k t - (1 - t)) / (k t +
/// (1 - t))`, `k = sqrt(w2 / w0)`: at an infinite `t` that is `tan(a / 4) (k + 1) / (k - 1)`. With
/// equal end weights it is the point opposite the middle, `PI - a / 2` past the end. An arc that is
/// itself the continuation of one before it is on that one's polynomial, and ends opposite the
/// middle of that one: a quarter turn carried on by 121.5 degrees has 13.5 left, not 119.25.
fn left_on_last_arc(
    cur: &BSplineSurface,
    source: &Local,
    side: BoxSide,
    f: &Frame,
    iso: Iso,
) -> Result<f64> {
    let middle = side.point(&knot_box(cur)?, 0.5);
    let x_side = cur.evaluate_point(middle)?;
    // the arc runs from the knot before the side's
    let start = source.before_end(0)?;
    let knot = if side.is_high() { start } else { -start };
    let from = cur.evaluate_point(if side.is_u() {
        Point2::new(knot, middle.y)
    } else {
        Point2::new(middle.x, knot)
    })?;
    let Some((centre, _, _)) = circle(f, iso, x_side)? else {
        return Err(on_axis());
    };
    let arc = angle(from - centre, x_side - centre);
    // its end weights, off any row (the rows' weights are one row's by a factor each): the first by
    // the knot `start` put in until it is a point of the net
    let (end, before) = (source.end()?, source.before_end(1)?);
    let Some([.., a, b, c]) = source.rows.first().map(Vec::as_slice) else {
        return Err(super::op_err());
    };
    let first = ((end - start) * a[3] + (start - before) * b[3]) / (end - before);
    let ratio = c[3] / first;
    if !(ratio.is_finite() && ratio > 0.0) {
        return Err(refused(ExtendRefusal::WeightVanishes, None));
    }
    let k = ratio.sqrt();
    let (sin, cos) = det::sin_cos(0.25 * arc);
    Ok(2.0 * det::atan2((k + 1.0) * sin, (k - 1.0) * cos) - 0.5 * arc)
}

/// `cur` continued past `side` round the tube by all of `distance`, less than the turn left open:
/// by its last arc ([`extend_side`]) up to [`EVEN`] of where its parameter ends
/// ([`left_on_last_arc`]), and farther by arcs of the torus of their own from the side on
/// ([`tube_arcs`]). `None` for a distance below the side's resolution.
///
/// # Errors
/// As [`extend_side`] and [`tube_arcs`].
fn tube_side_on(
    cur: &BSplineSurface,
    side: BoxSide,
    f: &Frame,
    iso: Iso,
    implicit: &Implicit,
    distance: f64,
) -> Result<Option<(BSplineSurface, Across, bool, f64)>> {
    let (Iso::Tube { major, minor }, Some(net)) = (iso, cur.gw_nurb()) else {
        return Err(not_arcs_round_the_tube());
    };
    let turn = distance / minor;
    if turn <= EVEN * left_on_last_arc(cur, &Local::of(net, side)?, side, f, iso)? {
        return extend_side(cur, side, f, (iso, turn), implicit, distance);
    }
    tube_arcs(cur, side, f, (major, minor), turn).map(Some)
}

/// A form that does not run round its torus's tube by rational quadratic arcs.
fn not_arcs_round_the_tube() -> SolidError {
    SolidError::Unsupported {
        operation: OP,
        reason: "a form round its tube not of rational quadratic arcs",
    }
}

/// `cur` turned on round the tube of radii `major` and `minor` past `side` by `turn` radians, in
/// equal arcs of [`WIDEST_ARC`] at most, as [`turn_side`] turns one on round the axis: the profile,
/// a circle in the plane through the axis, turned about its centre there, and carried to every row
/// as the form revolves it ([`on_definition`]).
///
/// # Errors
/// As [`turn_side`].
fn tube_arcs(
    cur: &BSplineSurface,
    side: BoxSide,
    f: &Frame,
    (major, minor): (f64, f64),
    turn: f64,
) -> Result<(BSplineSurface, Across, bool, f64)> {
    let net = cur.gw_nurb().ok_or_else(not_arcs_round_the_tube)?;
    let (p, q) = net.degrees();
    if !net.is_rational() || (if side.is_u() { p } else { q }) != 2 {
        return Err(not_arcs_round_the_tube());
    }
    let (slices, knots) = outward(net, side);
    let ([.., inner, joint], [.., before, end, _, _]) = (slices.as_slice(), knots.as_slice())
    else {
        return Err(not_arcs_round_the_tube());
    };
    let point = |c: &CPoint| Vec3::new(c.x / c.w, c.y / c.w, c.z / c.w);
    // the profile's row: the joint nearest the axis (the others are its scaled copies, the middles
    // of the arcs round the axis)
    let away = |c: &CPoint| radial(f, point(c)).length();
    let nearest = joint
        .iter()
        .zip(inner)
        .min_by(|(a, _), (b, _)| away(a).total_cmp(&away(b)));
    let Some((c, i)) = nearest else {
        return Err(not_arcs_round_the_tube());
    };
    let rho = away(c);
    if rho.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return Err(on_axis());
    }
    // about the profile circle's centre: along the radius from the axis, and along the axis
    let dir = radial(f, point(c)) * (1.0 / rho);
    let plane = |x: Vec3| {
        let d = x - f.origin;
        (dir.dot(d) - major, f.axis.dot(d))
    };
    let ((a0, b0), (a1, b1)) = (plane(point(c)), plane(point(i)));
    // the way the profile runs outward: from the point before the side's, on its tangent there
    let sense = if a0 * (b0 - b1) - b0 * (a0 - a1) < 0.0 {
        -1.0
    } else {
        1.0
    };
    let arcs = (1..3_u32)
        .find(|&n| turn <= f64::from(n) * WIDEST_ARC)
        .unwrap_or(3);
    let arc = turn / f64::from(arcs);
    let (half_sin, half_cos) = det::sin_cos(0.5 * arc);
    // the parameter's speed kept over the joint: an arc's own at its ends is
    // `2 minor sin(arc / 2)` over its parameter length
    let speed = 2.0 * (i.w / c.w) * (point(c) - point(i)).length() / (end - before).abs();
    let span = 2.0 * minor * half_sin / speed;
    // the profile past the joint: each point along the radius and the axis, and its weight by the
    // joint's
    let turned = |phi: f64, scale: f64| {
        let (sin, cos) = det::sin_cos(sense * phi);
        (
            (a0 * cos - b0 * sin) * scale + major,
            (a0 * sin + b0 * cos) * scale,
        )
    };
    let profile: Vec<((f64, f64), f64)> = (0..arcs)
        .flat_map(|n| {
            let from = f64::from(n) * arc;
            [
                (turned(from + 0.5 * arc, 1.0 / half_cos), half_cos),
                (turned(from + arc, 1.0), 1.0),
            ]
        })
        .collect();
    let rows: Vec<Vec<CPoint>> = joint
        .iter()
        .map(|c| {
            let template = radial(f, point(c)) * (1.0 / rho);
            profile
                .iter()
                .map(|&((s, h), ratio)| {
                    let (x, w) = (f.origin + f.axis * h + template * s, c.w * ratio);
                    CPoint::new(x.x * w, x.y * w, x.z * w, w)
                })
                .collect()
        })
        .collect();
    let grown = with_arcs(net, side, (slices, knots), &rows, (arcs, span))?;
    let length = minor * turn;
    let rounding = gamma(64) * (length + f.size);
    let across = Across {
        enclosure: Bracket {
            lower: (length - rounding).max(0.0),
            upper: length + rounding,
        },
        truncation: 0.0,
        rounding,
        converged: true,
        resolution: 0.0,
    };
    Ok((
        BSplineSurface::from_gw_nurb(&grown),
        across,
        false,
        rounding,
    ))
}

/// The points of a net, its two directions exchanged.
fn transposed(net: &[Vec<CPoint>]) -> Vec<Vec<CPoint>> {
    let width = net.first().map_or(0, Vec::len);
    (0..width)
        .map(|j| net.iter().filter_map(|row| row.get(j).copied()).collect())
        .collect()
}

/// `cur` continued Natural past `side` by `distance` across it, capped (module docs; round the
/// axis at the turn `most`): the result, its across length, whether the cap stopped it, and its
/// construction bound; `None` where the (capped) distance is below the side's resolution
/// ([`below_resolution`]).
fn extend_side(
    cur: &BSplineSurface,
    side: BoxSide,
    f: &Frame,
    (iso, most): (Iso, f64),
    implicit: &Implicit,
    distance: f64,
) -> Result<Option<(BSplineSurface, Across, bool, f64)>> {
    let net = cur.gw_nurb().ok_or_else(|| {
        SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the net continued past the side has no NURB, though it is the carrier's form proved by reading its NURB or an extension built from a NURB",
            },
        )
    })?;
    if matches!(iso, Iso::Ruling) && (if side.is_u() { net.p() } else { net.q() }) != 1 {
        return Err(SolidError::Unsupported {
            operation: OP,
            reason: "a cone's form is not straight along its rulings",
        });
    }
    let source = Local::of(net, side)?;
    let dom = knot_box(cur)?;
    let straight = (if side.is_u() { net.p() } else { net.q() }) == 1;
    let middle = side.point(&dom, 0.5);
    let made = |e: f64| -> Result<Built> {
        let Some(g) = source.extended(Continuity::Natural, e)? else {
            return Ok(Built::WeightVanishes);
        };
        if !g.is_finite() {
            return Ok(Built::NotExact);
        }
        let bound = g.bound();
        let out = g.surface(side)?;
        if !keeps(net, &out, side)? {
            return Err(SolidError::port_invariant(
                OP,
                "the extension moved the source's net",
            ));
        }
        let Some(out) = on_definition(&out, side, f, iso, implicit)? else {
            return Ok(Built::WeightVanishes);
        };
        let out = if straight {
            joint_removed(&out, side, side.at(&dom))?
        } else {
            out
        };
        let Some(made) = super::extension_surface(net, &out) else {
            return Ok(Built::NotExact);
        };
        Ok(Built::Surface(made, bound))
    };
    // the iso across the side at its middle, from the side (0) to the extension's end (1)
    let from = side.at(&dom);
    let at = |s: &BSplineSurface, t: f64| -> Point2 {
        let end = knot_box(s).map_or(from, |d| side.at(&d));
        let x = from + t * (end - from);
        if side.is_u() {
            Point2::new(x, middle.y)
        } else {
            Point2::new(middle.x, x)
        }
    };
    let sense = source_iso(cur, &dom, side, middle)?;
    let measure = |s: &BSplineSurface| -> Result<f64> {
        let x0 = s.evaluate_point(at(s, 0.0))?;
        let x1 = s.evaluate_point(at(s, 1.0))?;
        length(f, iso, sense, x0, x1)
    };
    let value = |e: f64| -> Result<Probe> {
        Ok(match made(e)? {
            Built::Surface(s, _) => Probe::Value(measure(&s)?),
            Built::WeightVanishes => Probe::WeightVanishes,
            Built::NotExact => Probe::NotExact,
        })
    };
    // the length across an extension whose construction bound is `bound`, with the closed
    // form's rounding (the evaluations at the points' size, the products, the atan2) and the
    // points' construction bound through the angle
    let across_of = |s: &BSplineSurface, bound: f64| -> Result<Across> {
        let length = measure(s)?;
        let rounding = gamma(64) * (length + f.size) + 4.0 * bound;
        Ok(Across {
            enclosure: Bracket {
                lower: (length - rounding).max(0.0),
                upper: length + rounding,
            },
            truncation: 0.0,
            rounding,
            converged: true,
            // a closed form at the points' size: its rounding part is sized on the part
            resolution: 0.0,
        })
    };
    // the cap, from the side's middle point and the iso's other end inside the source
    let x_side = cur.evaluate_point(middle)?;
    let inside = {
        let (lo, hi) = (dom.min(), dom.max());
        match side {
            BoxSide::UMin => Point2::new(hi.x, middle.y),
            BoxSide::UMax => Point2::new(lo.x, middle.y),
            BoxSide::VMin => Point2::new(middle.x, hi.y),
            BoxSide::VMax => Point2::new(middle.x, lo.y),
        }
    };
    let x_in = cur.evaluate_point(inside)?;
    let cap = match iso {
        Iso::Parallel => radial(f, x_side).length() * most,
        Iso::Meridian { radius } => {
            // toward the pole the latitude climbs to
            let (h0, h_in) = (f.axis.dot(x_side - f.origin), f.axis.dot(x_in - f.origin));
            let pole = if h0 > h_in { f.axis } else { f.axis * -1.0 };
            radius * angle(x_side - f.origin, pole)
        }
        Iso::Tube { minor, .. } if f.ends_apart => {
            minor
                * f.tube_left
                    .min(EVEN * left_on_last_arc(cur, &source, side, f, iso)?)
        }
        Iso::Tube { minor, .. } => minor * f.tube_left,
        Iso::Ruling => match f.apex {
            Some(apex) if (x_side - apex).length() < (x_in - apex).length() => {
                (x_side - apex).length()
            }
            _ => f64::INFINITY,
        },
    };
    let target = distance.min(cap);
    let capped = target < distance;
    let least = source.least_step()?;
    if let Built::Surface(g, bound) = made(least)? {
        if below_resolution(Some(&across_of(&g, bound)?), bound, target) {
            return Ok(None);
        }
    }
    let e = reach(&value, target, source.range()?, least)?;
    let Built::Surface(grown, bound) = made(e)? else {
        return Err(SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the extension at the distance the solve reached could not be made, though the solve returns only an ask it made and measured, and making an ask is deterministic",
            },
        ));
    };
    let across = across_of(&grown, bound)?;
    certify_iso(&grown, side, middle, f, iso)?;
    Ok(Some((grown, across, capped, bound)))
}

/// `out`, a net of degree 1 across `side` continued Natural past it, with the joint knot
/// `joint` (the source's old end, now of multiplicity 1) removed: the span widened. Exact:
/// the continuation of a straight row is its own line, so the row at the joint lies on the
/// segment between its neighbours at the knots' ratio (on the homogeneous rows, so a rational
/// row too), and dropping it leaves the same surface on the same parameters. The analytic's
/// canonical form is one straight span (a plane's 2 x 2 net, a cone's two end circles), which
/// is what the kind's recognisers read; a joint left would make it two.
///
/// # Errors
///
/// `SM_ERR` where the joint is not a single interior knot of `out`; those of the net.
fn joint_removed(out: &Net, side: BoxSide, joint: f64) -> Result<Net> {
    let (p, q) = out.degrees();
    let knots = if side.is_u() {
        out.u_knots()
    } else {
        out.v_knots()
    };
    let last = knots.len().checked_sub(1).ok_or_else(|| {
        SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the extension's knot vector across the side is empty, though a NURB's knot vectors hold degree + 1 knots at each end",
            },
        )
    })?;
    let at: Vec<usize> = (0..knots.len())
        .filter(|&i| knots.get(i) == Some(&joint))
        .collect();
    let &[i] = at.as_slice() else {
        return Err(SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the joint is not a single knot of the extension, though the degree 1 continuation keeps the source's clamped end knot once, as the joint, and adds its own end knots past it",
            },
        ));
    };
    // degree 1, clamped: an interior knot has two knots on each side, and the control
    // point at knot index i is point i - 1
    let row = match i.checked_sub(1) {
        Some(row) if i >= 2 && i.checked_add(2).is_some_and(|j| j <= last) => row,
        _ => {
            return Err(SolidError::surface(
                    OP,
                    SurfaceFailure::Defect {
                        why: "the joint is not an interior knot of the extension, though the source's two clamped start knots precede it and the continuation's two end knots follow it",
                    },
                ))
        }
    };
    let kept: Vec<f64> = knots
        .iter()
        .enumerate()
        .filter(|&(j, _)| j != i)
        .map(|(_, &x)| x)
        .collect();
    let mut net = out.cpts();
    if side.is_u() {
        if row >= net.len() {
            return Err(SolidError::surface(
                OP,
                SurfaceFailure::Defect {
                    why: "the joint's control row is outside the net, though an interior knot i of a degree 1 net has its row i - 1 inside it",
                },
            ));
        }
        net = net
            .into_iter()
            .enumerate()
            .filter(|&(j, _)| j != row)
            .map(|(_, r)| r)
            .collect();
        Net::new(net, p, q, kept, out.v_knots().to_vec())
    } else {
        for r in &mut net {
            if row >= r.len() {
                return Err(SolidError::surface(
                    OP,
                    SurfaceFailure::Defect {
                        why: "the joint's control row is outside a row of the net, though an interior knot i of a degree 1 net has its point i - 1 in every row",
                    },
                ));
            }
            *r = std::mem::take(r)
                .into_iter()
                .enumerate()
                .filter(|&(j, _)| j != row)
                .map(|(_, x)| x)
                .collect();
        }
        Net::new(net, p, q, out.u_knots().to_vec(), kept)
    }
}

/// Whether the iso across `side` of `s`, a net continued past that side, at the side's middle
/// `middle` is the closed form's curve past the joint: every homogeneous control point of its
/// last span (the joint's and the `deg` past it, `deg` the degree across the side) in a plane
/// normal to the axis (a parallel) or through it (a meridian, a tube), within its rounding; a
/// ruling is straight by its degree. Refused as not exact otherwise.
///
/// The points before the joint are the source's own and are not held to this: the length is
/// measured from the joint on, and a source whose net a recogniser read as the analytic (a
/// chamfer's cone) is off its label by what [`AnalyticSupport::check`] accepts, which is more
/// than one iso's rounding. The whole result is still proved on the analytic by [`lies_on`].
///
/// The limit is the rounding of the test, counted (definitions-and-certificates.md §4.4,
/// §7.5). The iso's control point `c_j = (h_j, w_j)` is `L = q - m` de Boor levels of the
/// net's points across the side (`extract_iso_crv`: `q` the degree across, `m` the knot's
/// multiplicity at the middle; a boundary row is copied, `L = 0`), so it is within `γ_(12L)`
/// of its stencil's size (12 operations a level, as `eval::collapse` counts them), per
/// coordinate. With `H_j` and `W_j` the largest coordinate and weight of point `j`'s stencil
/// (the `q + 1` net points it is made from), `|o|` the largest coordinate of the axis's
/// origin and `1.75 >= √3` the norm of a unit normal over its largest coordinate, write
/// `A_j = 1.75 (H_j + |o| W_j) + |height| W_j`. Then:
///
/// | term | count | what it bounds |
/// |---|---|---|
/// | the point and its test | `γ_(12L+6) A_j` | the de Boor levels, `h - o w` (2), the dot product with the normal (3), the height times `w` and the difference (1 together, chained) |
/// | a parallel's height | `γ_(12L+7) A_0 \|w_j\| / (\|w_0\| - γ_(12L) W_0)` | the height read off the first point: its levels, the same five operations and the division |
/// | a meridian's or tube's normal | `2 (γ_(12L+8) A_k / (\|w_k\| - γ_(12L) W_k) / \|far\| + γ_12) · 1.75 (H_j + \|o\| W_j)` | the normal `unit(axis × far)` from the farthest point `k`: its levels, `x / w` and the radial part (8), the cross product and the unit (with the stored axis's own rounding, 12); a unit vector moves at most `2 \|δc\| / \|c\|` |
/// | the limit itself | `× (1 + γ_16)` | the limit's own operations, rounded outward |
///
/// Taken at the stencil's size, not the point's: a de Boor level rounds its inputs, the
/// stencil, so an iso point far smaller than its rows (a parallel at a long cylinder's
/// middle) has the rows' rounding. Measured on the offset and extension goldens before this
/// count (#15039), every point was off its plane by at most 0.0123 of the tuned limit
/// `8 γ_32 (|c| + size |w| + |height| |w|)`, which this replaces.
fn certify_iso(
    s: &BSplineSurface,
    side: BoxSide,
    middle: Point2,
    f: &Frame,
    iso: Iso,
) -> Result<()> {
    if matches!(iso, Iso::Ruling) {
        return Ok(());
    }
    let net = s.gw_nurb().ok_or_else(|| {
        SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the extension certified on its iso has no NURB, though the continuation built it from a NURB",
            },
        )
    })?;
    let (t, dir) = if side.is_u() {
        (middle.y, Direction::U)
    } else {
        (middle.x, Direction::V)
    };
    let curve = extract_iso_crv(net, t, dir)?;
    let stencils = iso_stencils(net, side.is_u(), t)?;
    let weight = |w: f64| if w == NOW { 1.0 } else { w };
    let o = f.origin.x.abs().max(f.origin.y.abs()).max(f.origin.z.abs());
    // (x_j = h_j - o w_j, w_j, the stencil's (H_j, W_j))
    let mut points: Vec<(Vec3, f64, (f64, f64))> = curve
        .cpts()
        .iter()
        .zip(&stencils.sizes)
        .map(|(p, &size)| {
            let w = weight(p.w);
            (Vec3::new(p.x, p.y, p.z) - f.origin * w, w, size)
        })
        .collect();
    if points.len() != curve.cpts().len() {
        return Err(SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the iso and the net's stencils differ in count, though both have one entry per row of the net across the side",
            },
        ));
    }
    // the span past the joint
    let (p, q) = net.degrees();
    let span = (if side.is_u() { p } else { q }) + 1;
    if side.is_high() {
        let before = points.len().saturating_sub(span);
        points = points.into_iter().skip(before).collect();
    } else {
        points.truncate(span);
    }
    let Some(&(x0, w0, (h0, ww0))) = points.first() else {
        return Err(SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why:
                    "the iso has no control points, though an extracted iso has degree + 1 or more",
            },
        ));
    };
    let levels = stencils.levels;
    let g = |ops: usize| gamma(12 * levels + ops);
    let lift = |h: f64, ww: f64| NORM_OVER_MAX * (h + o * ww);
    // the exact weight's least magnitude, from a computed one
    let least = |w: f64, ww: f64| w.abs() - gamma(12 * levels) * ww;
    // the plane's normal, its offset from the origin per unit weight, and the plane's own
    // error as a part per unit weight (a parallel's height) and per lifted size (a normal)
    let (n, height, per_w, turn) = if matches!(iso, Iso::Parallel) {
        let height = f.axis.dot(x0) / w0;
        let d0 = least(w0, ww0);
        if d0.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
            return Err(refused(ExtendRefusal::NotExact, None));
        }
        let a0 = lift(h0, ww0) + height.abs() * ww0;
        (f.axis, height, g(7) * a0 / d0, 0.0)
    } else {
        // through the axis and the iso: its farthest point from the axis sets it
        let (far, (wk, (hk, wwk))) = points
            .iter()
            .map(|&(x, w, size)| {
                let d = x * (1.0 / w);
                (d - f.axis * f.axis.dot(d), (w, size))
            })
            .fold((Vec3::ZERO, (1.0, (0.0, 0.0))), |m, d| {
                if d.0.length() > m.0.length() {
                    d
                } else {
                    m
                }
            });
        let dk = least(wk, wwk);
        let reach = far.length();
        if dk.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater)
            || reach.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater)
        {
            return Err(refused(ExtendRefusal::NotExact, None));
        }
        let turn = 2.0 * (g(8) * lift(hk, wwk) / dk / reach + gamma(12));
        // (its radial part is normal to the axis and positive, but may be infinite: its
        // distance from the axis is not finite)
        let n = unit(f.axis.cross(far)).ok_or_else(on_axis)?;
        (n, 0.0, 0.0, turn)
    };
    for &(x, w, (h, ww)) in &points {
        let off = n.dot(x) - height * w;
        let lifted = lift(h, ww);
        let a = lifted + height.abs() * ww;
        let limit = (g(6) * a + per_w * w.abs() + turn * lifted) * (1.0 + gamma(16));
        // written to accept, so a NaN refuses
        if off.abs() <= limit {
            continue;
        }
        return Err(refused(ExtendRefusal::NotExact, None));
    }
    Ok(())
}

/// `1.75`, at least `√3`: the Euclidean norm of a vector over its largest coordinate, so a
/// unit normal's dot product with `x` is at most this times `x`'s largest coordinate.
const NORM_OVER_MAX: f64 = 1.75;

/// The net's points each control point of an iso is made from (module `certify_iso`).
struct IsoStencils {
    /// The de Boor levels the iso is made with: the degree across less the knot's
    /// multiplicity at the parameter (0 where the iso is a boundary row, copied).
    levels: usize,
    /// For each iso control point, the largest coordinate and the largest weight of its
    /// stencil.
    sizes: Vec<(f64, f64)>,
}

/// The stencils of the iso of `net` along u at `v = t` (`along_u`) or along v at `u = t`:
/// for each iso point, the `q + 1` net points across whose de Boor levels make it (the
/// span holding `t`, as `extract_iso_crv` finds it), and the levels.
///
/// # Errors
///
/// `SM_ERR` where the knots hold no span at `t`.
fn iso_stencils(net: &Net, along_u: bool, t: f64) -> Result<IsoStencils> {
    let (p, q) = net.degrees();
    let (knots, deg) = if along_u {
        (net.v_knots(), q)
    } else {
        (net.u_knots(), p)
    };
    // the last span whose start is at most t, within the clamped spans
    let last = knots.len().checked_sub(deg + 2).ok_or_else(|| {
        SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the knots across the side are fewer than degree + 2, though a NURB holds degree + 1 knots at each end",
            },
        )
    })?;
    let span = (deg..=last)
        .rev()
        .find(|&i| knots.get(i).is_some_and(|&k| k <= t))
        .unwrap_or(deg);
    let mult = knots.iter().filter(|&&k| k == t).count();
    let levels = deg.saturating_sub(mult);
    let first = span.checked_sub(deg).ok_or_else(|| {
        SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the iso's span starts below the degree, though it is searched from the degree up",
            },
        )
    })?;
    let cpts = net.cpts();
    let size = |c: &CPoint| {
        let w = if c.w == NOW { 1.0 } else { c.w };
        (c.x.abs().max(c.y.abs()).max(c.z.abs()), w.abs())
    };
    let fold = |a: (f64, f64), b: (f64, f64)| (a.0.max(b.0), a.1.max(b.1));
    let sizes: Vec<(f64, f64)> = if along_u {
        cpts.iter()
            .map(|row| {
                row.iter()
                    .skip(first)
                    .take(deg + 1)
                    .map(size)
                    .fold((0.0, 0.0), fold)
            })
            .collect()
    } else {
        let width = cpts.first().map_or(0, Vec::len);
        (0..width)
            .map(|j| {
                cpts.iter()
                    .skip(first)
                    .take(deg + 1)
                    .filter_map(|row| row.get(j))
                    .map(size)
                    .fold((0.0, 0.0), fold)
            })
            .collect()
    };
    Ok(IsoStencils { levels, sizes })
}

/// `out`, a net continued Natural past `side` (its `deg` points past the joint in each row
/// across, `deg` its degree across the side), with those points rebuilt from the analytic's
/// definition (module docs, **The extension from the definition**): the joint's points and
/// the continuation's parameters (where along the analytic each new point is, and the
/// weights that place it) are kept, and the points are put on the analytic by its own data.
///
/// `None` where the continuation turned a half turn or more (no quadratic arc's weights
/// are all positive there), as the continuation gives where a weight vanishes.
///
/// # Errors
///
/// `Unsupported` where the rows across a side round the axis, a sphere's meridian or a
/// torus's tube are not rational quadratic arcs; `SM_ERR` where a joint point is on the
/// axis or the net is short.
fn on_definition(
    out: &Net,
    side: BoxSide,
    f: &Frame,
    iso: Iso,
    implicit: &Implicit,
) -> Result<Option<Net>> {
    let (p, q) = out.degrees();
    let deg = if side.is_u() { p } else { q };
    let mut cpts = out.cpts();
    let rational = out.is_rational();
    let n_along = if side.is_u() {
        cpts.len()
    } else {
        cpts.first().map_or(0, Vec::len)
    };
    let rows = if side.is_u() {
        cpts.first().map_or(0, Vec::len)
    } else {
        cpts.len()
    };
    // the index along the side's direction of the joint (k = 0) and of the k-th point past it
    let index = |k: usize| -> Result<usize> {
        let i = if side.is_high() {
            n_along.checked_sub(deg + 1).map(|j| j + k)
        } else {
            deg.checked_sub(k)
        };
        i.filter(|&i| i < n_along).ok_or_else(|| {
            SolidError::surface(
                OP,
                SurfaceFailure::Defect {
                    why: "the k-th point past the joint is outside the net, though the continuation adds degree points past the joint and a net has degree + 1 or more",
                },
            )
        })
    };
    let is_u = side.is_u();
    let slot = |cp: &mut [Vec<CPoint>], a: usize, r: usize| -> Result<CPoint> {
        Ok(*slot_mut(cp, is_u, a, r)?)
    };
    // a control point as its 3D point and its weight
    let point = |c: &CPoint| -> (Vec3, f64) {
        let w = if c.w == NOW { 1.0 } else { c.w };
        (Vec3::new(c.x / w, c.y / w, c.z / w), w)
    };
    let put = |c: &mut CPoint, x: Vec3, w: f64| {
        *c = if rational {
            CPoint::new(x.x * w, x.y * w, x.z * w, w)
        } else {
            CPoint::new(x.x, x.y, x.z, NOW)
        };
    };
    // each row's joint point and the points past it, as continued
    let mut joint = Vec::new();
    let mut past = Vec::new();
    for r in 0..rows {
        joint.push(point(&slot(&mut cpts, index(0)?, r)?));
        let mut row = Vec::new();
        for k in 1..=deg {
            row.push(point(&slot(&mut cpts, index(k)?, r)?));
        }
        past.push(row);
    }
    let mut rebuilt: Vec<Vec<(Vec3, f64)>> = Vec::new();
    match (*implicit, iso) {
        // a plane: each point the plane's at its own coordinates in the plane
        (Implicit::Plane { origin, normal }, _) => {
            for row in &past {
                rebuilt.push(
                    row.iter()
                        .map(|&(x, w)| (x - normal * normal.dot(x - origin), w))
                        .collect(),
                );
            }
        }
        // a cone's ruling: each point at its height along the axis, at the cone's radius
        // there, in its row's own direction from the axis (and its row's scale: a point off
        // the cone in the form, the middle of an arc, is that much off it again)
        (
            Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            },
            Iso::Ruling,
        ) => {
            let at = |h: f64| radius + tan_angle * h;
            for (&(j, _), row) in joint.iter().zip(&past) {
                let d = j - origin;
                let h = axis.dot(d);
                let rho = at(h);
                if !(rho.is_finite() && rho.abs() > 0.0) {
                    // the joint row at the cone's apex, on its axis
                    return Err(on_axis());
                }
                let template = (d - axis * h) * (1.0 / rho);
                rebuilt.push(
                    row.iter()
                        .map(|&(x, w)| {
                            let h = axis.dot(x - origin);
                            (origin + axis * h + template * at(h), w)
                        })
                        .collect(),
                );
            }
        }
        // round the axis: each row a circle about the axis, its arc past the joint turned
        // about the axis from the joint's point by the angle the continuation reached
        (_, Iso::Parallel) => {
            if deg != 2 {
                return Err(SolidError::Unsupported {
                    operation: OP,
                    reason: "a form round its axis not of rational quadratic arcs",
                });
            }
            let (origin, axis) = (f.origin, f.axis);
            // every row turns by the same angle and ends at the same weight ratio (the form is
            // a tensor product): take them from the row farthest from the axis, since a row on
            // the axis (a pole) has no angle. A ratio per row would differ by the rounding of
            // the continuation, and rows far apart along the axis turn that into a height:
            // the iso between them leaves its plane
            let mut far = (0.0_f64, 0.0_f64, 1.0_f64);
            for (&(j, wj), row) in joint.iter().zip(&past) {
                let &[_, (end, wn)] = row.as_slice() else {
                    return Err(SolidError::surface(
                        OP,
                        SurfaceFailure::Defect {
                            why: "a row past the joint does not have two points, though each row takes the degree's points past it and the degree was just checked 2",
                        },
                    ));
                };
                let centre = origin + axis * axis.dot(j - origin);
                let (r0, r1) = (j - centre, end - centre);
                if r0.length() > far.0 {
                    far = (
                        r0.length(),
                        det::atan2(axis.dot(r0.cross(r1)), r0.dot(r1)),
                        wn / wj,
                    );
                }
            }
            if !(far.0.is_finite() && far.0 > 0.0) {
                // every joint row on the axis: none turns about it
                return Err(on_axis());
            }
            let delta = far.1;
            let half = 0.5 * delta;
            if det::cos(half).is_nan() || det::cos(half) <= 0.0 {
                return Ok(None);
            }
            for &(j, wj) in &joint {
                let wn = wj * far.2;
                let centre = origin + axis * axis.dot(j - origin);
                let r0 = j - centre;
                let turn = |phi: f64| r0 * det::cos(phi) + axis.cross(r0) * det::sin(phi);
                rebuilt.push(vec![
                    (
                        centre + turn(half) * (1.0 / det::cos(half)),
                        det::cos(half) * (wj * wn).sqrt(),
                    ),
                    (centre + turn(delta), wn),
                ]);
            }
        }
        // a sphere's meridian or a torus's tube: the profile, a circle in the plane through
        // the axis, turned about its centre in that plane from the joint's point by the angle
        // the continuation reached, then carried to every row as the form revolves it
        (_, Iso::Meridian { .. } | Iso::Tube { .. }) => {
            if deg != 2 {
                return Err(SolidError::Unsupported {
                    operation: OP,
                    reason: "a form along its profile not of rational quadratic arcs",
                });
            }
            let (origin, axis) = (f.origin, f.axis);
            let major = match iso {
                Iso::Tube { major, .. } => major,
                _ => 0.0,
            };
            // the profile's row: the joint nearest the axis (the others are its scaled
            // copies, the middles of the arcs round the axis)
            let flat = |x: Vec3| {
                let d = x - origin;
                d - axis * axis.dot(d)
            };
            let mut r_ref = 0;
            for (r, &(x, _)) in joint.iter().enumerate() {
                let best = joint
                    .get(r_ref)
                    .map_or(f64::INFINITY, |&(y, _)| flat(y).length());
                if flat(x).length() < best {
                    r_ref = r;
                }
            }
            let (Some(&(j, wj)), Some(&[_, (end, wn)])) =
                (joint.get(r_ref), past.get(r_ref).map(Vec::as_slice))
            else {
                return Err(SolidError::surface(
                    OP,
                    SurfaceFailure::Defect {
                        why: "the reference row is outside the rows, though it is an index of the joints, one per row as the rows past them, of two points each at degree 2",
                    },
                ));
            };
            let radial = flat(j);
            let rho = radial.length();
            if !(rho.is_finite() && rho > 0.0) {
                // the joint nearest the axis is on it (a pole)
                return Err(on_axis());
            }
            let dir = radial * (1.0 / rho);
            // the profile plane's coordinates (along the radial direction, along the axis)
            // about the profile circle's centre
            let plane = |x: Vec3| {
                let d = x - origin;
                (dir.dot(d) - major, axis.dot(d))
            };
            let (a0, b0) = plane(j);
            let (a1, b1) = plane(end);
            let delta = det::atan2(a0 * b1 - b0 * a1, a0 * a1 + b0 * b1);
            let turn = |phi: f64, s: f64| {
                let (c, sn) = (det::cos(phi), det::sin(phi));
                ((a0 * c - b0 * sn) * s + major, (a0 * sn + b0 * c) * s)
            };
            let half = 0.5 * delta;
            if det::cos(half).is_nan() || det::cos(half) <= 0.0 {
                return Ok(None);
            }
            let profile = [
                (
                    turn(half, 1.0 / det::cos(half)),
                    det::cos(half) * (wj * wn).sqrt() / wj,
                ),
                (turn(delta, 1.0), wn / wj),
            ];
            for &(jr, wr) in &joint {
                let template = flat(jr) * (1.0 / rho);
                rebuilt.push(
                    profile
                        .iter()
                        .map(|&((s, h), ratio)| (origin + axis * h + template * s, wr * ratio))
                        .collect(),
                );
            }
        }
        (_, Iso::Ruling) => {
            return Err(SolidError::surface(
                OP,
                SurfaceFailure::Defect {
                    why: "a sphere's or torus's side was continued along a ruling, though a ruling is the iso only of a plane or cone, whose arms come first",
                },
            ))
        }
    }
    for (r, row) in rebuilt.into_iter().enumerate() {
        for (k, (x, w)) in row.into_iter().enumerate() {
            put(slot_mut(&mut cpts, is_u, index(k + 1)?, r)?, x, w);
        }
    }
    Net::new(cpts, p, q, out.u_knots().to_vec(), out.v_knots().to_vec()).map(Some)
}

/// The control point `a` along `is_u`'s direction (u for true) in row `r` across it.
fn slot_mut(cp: &mut [Vec<CPoint>], is_u: bool, a: usize, r: usize) -> Result<&mut CPoint> {
    let (i, j) = if is_u { (a, r) } else { (r, a) };
    cp.get_mut(i)
        .and_then(|x| x.get_mut(j))
        .ok_or_else(|| {
            SolidError::surface(
                OP,
                SurfaceFailure::Defect {
                    why: "the control point is outside the net, though its index along the side is the continuation's own and its row one of the net's",
                },
            )
        })
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use super::*;
    use crate::surface::cone::p1::Cone;

    /// The limit `certify_iso` holds point `j` of a parallel of `form` across `side` to, for
    /// a net of degree 1 across with one span (both rows the stencil, one de Boor level),
    /// the axis's origin at 0, written out from the count in `certify_iso`'s docs so a change
    /// to the count fails here: `(γ_18 A_j + γ_19 A_0 |w_j| / (|w_0| - γ_12 W_0)) (1 + γ_16)`,
    /// `A = 1.75 H + |height| W`.
    fn limit(form: &BSplineSurface, side: BoxSide, j: usize, height: f64) -> f64 {
        let net = form.gw_nurb().unwrap();
        let w = |c: &CPoint| if c.w == NOW { 1.0 } else { c.w };
        // (H, W) over the points whose index along the iso is `i`: the whole stencil
        let stencil = |i: usize| {
            let mut hw = (0.0_f64, 0.0_f64);
            for (a, row) in net.cpts().iter().enumerate() {
                for (b, c) in row.iter().enumerate() {
                    if (if side.is_u() { a } else { b }) == i {
                        hw.0 = hw.0.max(c.x.abs()).max(c.y.abs()).max(c.z.abs());
                        hw.1 = hw.1.max(w(c).abs());
                    }
                }
            }
            hw
        };
        let (hj, wwj) = stencil(j);
        let (h0, ww0) = stencil(0);
        let a = |h: f64, ww: f64| 1.75 * h + height.abs() * ww;
        // both rows share their weights here, so the iso's weight is the stencil's
        (gamma(18) * a(hj, wwj) + gamma(19) * a(h0, ww0) * wwj / (ww0 - gamma(12) * ww0))
            * (1.0 + gamma(16))
    }

    /// A cylinder of radius 1 about z, 60 degrees round, 1000 long: rows far larger than
    /// the turn's own points, so a limit taken at the rows' size would be about 1000 times
    /// the one at the iso's.
    fn long_cylinder() -> BSplineSurface {
        cylinder(60.0)
    }

    /// The cylinder of radius 1 about z, 1000 long, `turn` degrees round.
    fn cylinder(turn: f64) -> BSplineSurface {
        let k = Kernel::default();
        let s = Surface::from(Cone::new_cylinder_bounded(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            1.0,
            0.0,
            turn,
            1000.0,
            false,
            false,
            false,
        ));
        crate::blend::fillet_section::station::as_b_spline(&k, &s)
            .unwrap()
            .unwrap()
            .into_owned()
    }

    /// The net with every control point of index `i` along the iso across `side` moved
    /// `delta` along the axis (its homogeneous `delta w`): the iso's point `i` moves by
    /// `delta`, the rest stay.
    fn moved(form: &BSplineSurface, side: BoxSide, i: usize, delta: f64) -> BSplineSurface {
        let net = form.gw_nurb().unwrap();
        let mut cpts = net.cpts();
        for (a, row) in cpts.iter_mut().enumerate() {
            for (b, c) in row.iter_mut().enumerate() {
                let along = if side.is_u() { a } else { b };
                if along == i {
                    let w = if c.w == NOW { 1.0 } else { c.w };
                    c.z += delta * w;
                }
            }
        }
        let (p, q) = net.degrees();
        BSplineSurface::from_gw_nurb(
            &Net::new(cpts, p, q, net.u_knots().to_vec(), net.v_knots().to_vec()).unwrap(),
        )
    }

    /// `certify_iso` refuses a parallel whose control point is off its plane by a fifth past
    /// the counted limit and passes one off by a fifth within it (#15039). The margin is the
    /// test's own rounding: the offset is computed at the size the limit bounds, so it is
    /// known only to a few of the limit's ulps-of-size, not to one ulp. The limit is at the
    /// stencil's size: both rows, 0 and 1000 along the axis, for the parallel at 500.
    #[test]
    fn the_turn_certificate_holds_the_iso_to_its_counted_rounding() {
        let form = long_cylinder();
        let frame = Frame {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            apex: None,
            size: 1.0,
            quarter: 0.0,
            tube_left: 0.0,
            ends_apart: false,
            arcs_on: false,
            u_round: None,
        };
        let dom = knot_box(&form).unwrap();
        let mut tested = 0;
        for side in BoxSide::ALL {
            let middle = side.point(&dom, 0.5);
            let (t, dir) = if side.is_u() {
                (middle.y, Direction::U)
            } else {
                (middle.x, Direction::V)
            };
            let iso = extract_iso_crv(form.gw_nurb().unwrap(), t, dir).unwrap();
            let pts = iso.cpts();
            // the parallel: every point at one height (the other side's iso is a ruling)
            let z = |c: &CPoint| c.z / if c.w == NOW { 1.0 } else { c.w };
            if pts.len() < 3 || pts.iter().any(|c| (z(c) - z(&pts[0])).abs() > 1e-9) {
                continue;
            }
            assert!(certify_iso(&form, side, middle, &frame, Iso::Parallel).is_ok());
            let lim = limit(&form, side, 1, z(&pts[0]));
            // the stencil's size, the rows at 0 and 1000, not the point's at 500
            assert!(lim > 1000.0 * 1.75 * gamma(18), "{side:?}: {lim:e}");
            let w1 = if pts[1].w == NOW { 1.0 } else { pts[1].w };
            let over = moved(&form, side, 1, 1.2 * lim / w1);
            assert!(
                certify_iso(&over, side, middle, &frame, Iso::Parallel).is_err(),
                "{side:?}: 1.2 times the limit passes"
            );
            let under = moved(&form, side, 1, 0.8 * lim / w1);
            assert!(
                certify_iso(&under, side, middle, &frame, Iso::Parallel).is_ok(),
                "{side:?}: 0.8 times the limit is refused"
            );
            tested += 1;
        }
        assert!(tested > 0, "no side's iso is the parallel");
    }

    /// `certify_iso` holds the span past the joint to the parallel's plane, and not the
    /// source's own spans before it: a cylinder of three arcs, one control point of a parallel
    /// moved ten times the limit along the axis, is refused where the point is one of the last
    /// arc's three at the side asked, and taken where it is one before them. A chamfer's cone
    /// read off its net is off its label by that much, and was refused an extension.
    #[test]
    fn the_turn_certificate_leaves_the_source_before_the_joint() {
        let form = cylinder(200.0);
        let frame = Frame {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            apex: None,
            size: 1.0,
            quarter: 0.0,
            tube_left: 0.0,
            ends_apart: false,
            arcs_on: false,
            u_round: None,
        };
        let dom = knot_box(&form).unwrap();
        let mut tested = 0;
        for side in BoxSide::ALL {
            let middle = side.point(&dom, 0.5);
            let (t, dir) = if side.is_u() {
                (middle.y, Direction::U)
            } else {
                (middle.x, Direction::V)
            };
            let n = extract_iso_crv(form.gw_nurb().unwrap(), t, dir)
                .unwrap()
                .cpts()
                .len();
            // the parallel: three arcs of three points sharing their ends (the other side's
            // iso is a ruling)
            if n != 7 {
                continue;
            }
            assert!(certify_iso(&form, side, middle, &frame, Iso::Parallel).is_ok());
            for i in 0..n {
                let bent = moved(&form, side, i, 10.0 * limit(&form, side, i, 500.0));
                let past = if side.is_high() { i + 3 >= n } else { i < 3 };
                assert_eq!(
                    certify_iso(&bent, side, middle, &frame, Iso::Parallel).is_err(),
                    past,
                    "{side:?}, point {i}"
                );
            }
            tested += 1;
        }
        assert_eq!(tested, 2, "the two sides round the axis");
    }
}
