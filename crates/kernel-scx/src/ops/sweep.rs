//! Sweeps and lofts: sweep along a path, helical sweep, lofts between sections, lofts to a point.
//!
//! Each function answers the `HeldKernel`/`HeldBody` method of its name. Bodies made from
//! profiles carry the history SolidCraft's builders name faces by: each wall from the profile segments it is swept from
//! ([`FaceOrigin::Profile`], numbered outer loop then holes), the caps ([`FaceOrigin::Cap`]), read
//! straight from scx's typed record of the faces by role.
//!
//! - [`sweep`]: `scx_make::sweep` along a path of lines and arcs where it builds the walls (any
//!   twist, end scale and orientation are scx's laws; rails are its `Rails`), else
//!   `scx_paths::sweep_point_path` (free-form paths; laws or rails through corners).
//! - [`sweep_helix`]: `scx_make::screw` about the helix's axis.
//! - [`loft`], [`loft_to_point`]: `scx_make::loft::loft_piecewise` (no joins: each matched
//!   piece skinned at its own parameter, solidcore's plain skin) / `loft_to_point`, or their
//!   railed forms, through the sections, which scx matches; every wall names the segments it runs
//!   over.
//! - [`loft_regions`] with no holes is [`loft`]; [`loft_to_point_tangent`] is scx's dome.

mod section;

use crate::scx::gaps::{Gap, unported};
use scx_brep::op::Outcome as _;
use std::collections::HashMap;
use std::sync::Arc;

use scx_brep::FaceId;
use scx_num::frame::Frame;
use scx_num::vector3d::{Point3, Vec3 as XVec3};
use solidcraft_kernel_api::history::{Change, EdgeOrigin, FaceOrigin, FaceProv};
use solidcraft_kernel_api::{BackendError, HeldBody, HeldHistory, Loop2, PathSpan, Plane, Region2, SweepOrientation};

use crate::scx::{ScxBody, ScxKernel, held, with_cx};

use section::{Into2, frame_on, normal};

fn p3(v: solidcraft_kernel_api::Vec3) -> Point3 {
    Point3::new(v.x, v.y, v.z)
}

fn v3(v: solidcraft_kernel_api::Vec3) -> XVec3 {
    XVec3::new(v.x, v.y, v.z)
}

/// The roles of a made body's faces: what each scx face was swept or lofted from.
#[derive(Default)]
struct Roles(HashMap<FaceId, Vec<FaceOrigin>>);

impl Roles {
    fn cap(&mut self, f: Option<FaceId>, end: bool) {
        if let Some(f) = f {
            self.0.entry(f).or_default().push(FaceOrigin::Cap { end });
        }
    }

    fn wall(&mut self, f: FaceId, segment: usize) {
        self.0.entry(f).or_default().push(FaceOrigin::Profile { segment });
    }

    /// `f` a wall over the profile segments `segments`, each named once (the parts of one halved
    /// curve share their wall).
    fn walls(&mut self, f: FaceId, segments: &[usize]) {
        for &segment in segments {
            if !self.0.get(&f).is_some_and(|o| o.contains(&FaceOrigin::Profile { segment })) {
                self.wall(f, segment);
            }
        }
    }

    /// A face at a corner of the path that is no wall and no cap (on a mitre plane): made by the
    /// sweep from no profile segment and no end, so it has no origin, as solidcore's cornered
    /// sweep recorded it.
    fn corner(&mut self, f: FaceId) {
        self.0.entry(f).or_default();
    }

    /// `body` held, with the history of a body made from no operands: each face's role.
    /// A face scx made that no role names is refused: the body is not the sweep's.
    fn held(self, body: scx_brep::Brep) -> Result<Arc<dyn HeldBody>, BackendError> {
        self.held_as(ScxBody::hold(body))
    }

    fn held_as(self, mut b: ScxBody) -> Result<Arc<dyn HeldBody>, BackendError> {
        let mut faces = Vec::with_capacity(b.ids().faces.len());
        for (i, f) in b.ids().faces.iter().enumerate() {
            let Some(mut origins) = self.0.get(f).cloned() else {
                return Err(BackendError::Failed(format!("scx: face {i} ({f:?}) has no role in scx's record of the faces")));
            };
            origins.sort_unstable();
            origins.dedup();
            faces.push((i as u64, FaceProv { origins, change: Change::Generated }));
        }
        let edges = (0..b.ids().edges.len()).map(|j| (j as u64, Vec::<EdgeOrigin>::new())).collect();
        b.history = Some(HeldHistory { operands: 0, faces, edges });
        Ok(held(b))
    }
}

/// An scx constructor's refusal, named for the gap list.
fn refused(what: &str, e: impl std::fmt::Display) -> BackendError {
    unported(Gap::ScxRefuses, format!("{what}: {e}"))
}

/// scx's refusal of a loft: one of the loft's input (a rail that misses, sections it cannot
/// pair) in the app's words, `count` sections; anything else as [`refused`].
fn loft_refused(what: &str, e: scx_make::MakeError, count: usize) -> BackendError {
    if let scx_make::MakeError::Loft(scx_make::loft::LoftError::Refused(r)) = &e {
        let plain = |k: crate::KernelError| match k {
            crate::KernelError::Invalid(m) => BackendError::Invalid(m),
            k => BackendError::Failed(k.to_string()),
        };
        return match crate::loft_shape::refusal(r, count, false) {
            // The same refusal, its place kept (decision 86).
            crate::KernelError::Located(l) => plain(l.error).at(l.at.located()),
            k => plain(k),
        };
    }
    refused(what, e)
}

/// A sweep path as scx's exact pieces where it is all lines and arcs; `None` where a piece is
/// free-form (a sketch curve or a Bézier span), which `scx_paths::sweep_point_path` takes.
pub(crate) fn exact_pieces(path: &[PathSpan]) -> Result<Option<Vec<scx_make::Piece>>, BackendError> {
    let mut out = Vec::with_capacity(path.len());
    for s in path {
        out.push(match s {
            PathSpan::Line { a, b } => scx_make::Piece::Line { from: p3(*a), to: p3(*b) },
            // An arc, or scx's exact screw piece (a helix): a turn run backwards is the same turn
            // or screw about the reversed axis, a helix's rise along that axis the same, as
            // scx_paths reads it.
            PathSpan::Arc { a, center, axis, angle } | PathSpan::Helix { a, center, axis, angle, .. } => {
                let k = v3(*axis).normalized().ok_or_else(|| BackendError::Invalid("scx: a path arc's axis has no direction".into()))?;
                let (k, angle) = if *angle < 0.0 { (-k, -angle) } else { (k, *angle) };
                match s {
                    PathSpan::Helix { rise, .. } => scx_make::Piece::Helix { centre: p3(*center), axis: k, start: p3(*a), angle, rise: *rise },
                    _ => scx_make::Piece::Arc { centre: p3(*center), axis: k, start: p3(*a), angle },
                }
            }
            PathSpan::Curve { .. } | PathSpan::Bezier(_) => return Ok(None),
        });
    }
    Ok(Some(out))
}

/// A sweep path piece as scx's path segment: a line, an arc, or a free-form span (a sketch
/// curve on its plane, or a rational Bézier span).
pub(crate) fn space_seg(s: &PathSpan) -> Result<scx_paths::PathSeg, BackendError> {
    let bad = |what: &str| BackendError::Invalid(format!("scx: a path {what} that is not finite"));
    Ok(match s {
        PathSpan::Line { a, b } => scx_paths::PathSeg::Line { a: p3(*a), b: p3(*b) },
        PathSpan::Arc { a, center, axis, angle } => scx_paths::PathSeg::Arc { a: p3(*a), centre: p3(*center), axis: v3(*axis), angle: *angle },
        PathSpan::Curve { plane, seg } => {
            let frame = crate::loft_shape::frame_of(plane).map_err(|e| BackendError::Invalid(e.to_string()))?;
            let seg = crate::loft_shape::segment_of(seg).map_err(|e| BackendError::Invalid(e.to_string()))?;
            scx_paths::PathSeg::of_segment(&frame, &seg).ok_or_else(|| bad("sketch curve"))?
        }
        PathSpan::Helix { a, center, axis, angle, rise } => {
            scx_paths::PathSeg::Helix { a: p3(*a), centre: p3(*center), axis: v3(*axis), angle: *angle, rise: *rise }
        }
        PathSpan::Bezier(b) => scx_paths::PathSeg::Bezier(scx_paths::SpaceBezier::new(&b.ctrl).ok_or_else(|| bad("span"))?),
    })
}

/// scx's refusal of a sweep: a profile it does not place (oblique to the path, or off it along a
/// free-form path or by laws) is the oblique-profile gap; the rest are its own refusals.
fn sweep_refused(what: &str, e: &scx_make::MakeError) -> BackendError {
    if let scx_make::MakeError::Refused(scx_make::Refusal::Placement { tilt, .. }) = e {
        // A tilt of the square root of 2: the profile's normal square to the path, so its plane
        // holds the path's direction.
        let along = if (tilt - std::f64::consts::SQRT_2).abs() <= 1e-9 { " (the profile lies along the path where it starts)" } else { "" };
        return unported(Gap::ObliqueProfile, format!("{what} does not place this profile on the path{along}: {e}"));
    }
    // A profile off the path whose plane the whole path runs in stays in that plane carried
    // along it and sweeps no volume: scx names it (scx PF5046), main's words (#29057).
    if let scx_make::MakeError::Refused(scx_make::Refusal::Law(scx_make::LawFault::InPathPlane)) = e {
        return BackendError::Invalid(
            "the profile lies in the path's own plane, so carried along the path it would stay in that plane and sweep no volume: draw the profile across the path".into(),
        );
    }
    // A profile carried as drawn (scx PF3080/3091, gate 778) that the path does not cross where
    // the sweep starts lies along the path there: it sweeps no volume.
    if let scx_make::MakeError::Refused(scx_make::Refusal::Law(scx_make::LawFault::Crossing { .. })) = e {
        return BackendError::Invalid(format!(
            "{what}: the profile lies along the path where the path does not cross its plane, so it sweeps no volume ({e})"
        ));
    }
    // Laws or rails out of range (a rail on the path, rails that stop short or meet): the
    // sweep's input is refused, in scx's words.
    if let scx_make::MakeError::Refused(scx_make::Refusal::Law(_)) = e {
        return BackendError::Invalid(format!("the sweep's guide rails or laws: {e}"));
    }
    crate::sweeps::path_refused(e).unwrap_or_else(|| refused(what, e))
}

/// [`sweep_refused`], a guide rail that ends short of the path's end saying how far short, in mm
/// along the path (`segs`), and how much of the path it covers, never rounded up to the whole
/// path (main's #33928): scx names the rail and the fault, not the length.
fn railed_refused(what: &str, e: &scx_make::MakeError, segs: &[scx_paths::PathSeg], rails: &[Vec<solidcraft_kernel_api::Vec3>]) -> BackendError {
    if let scx_make::MakeError::Refused(scx_make::Refusal::Law(scx_make::LawFault::Rail { rail, fault: scx_make::RailFault::Short, .. })) = e
        && let Some(end) = rails.get(*rail).and_then(|r| r.last())
        && let Some((stop, total)) = stops_at(segs, p3(*end))
    {
        // A shortfall under the last shown digit is said as such, never as 0 mm.
        let rounded = format!("{:.3}", total - stop);
        let rounded = rounded.trim_end_matches('0').trim_end_matches('.');
        let short = if rounded == "0" { "less than 0.001" } else { rounded };
        let percent = (100.0 * stop / total).clamp(0.0, 99.9);
        return BackendError::Invalid(format!(
            "a guide rail stops {short} mm short of the path's end (it reaches the path's plane {percent:.1}% of the way along it): the rail has to run the whole length of the path"
        ));
    }
    sweep_refused(what, e)
}

/// How far along the path `segs` the last plane square to it through `end` lies, and the path's
/// length: read between steps of the path ([`CROSSING_STEPS`] a piece) and halved down between
/// the two it lies between. `None` where `end` is not short of the path's end.
fn stops_at(segs: &[scx_paths::PathSeg], end: Point3) -> Option<(f64, f64)> {
    let mut total = 0.0;
    let mut stop = None;
    for seg in segs {
        let length = seg.length()?;
        // Positive while `end` is still ahead.
        let ahead = |f: f64| seg.along(f).map(|(p, t)| (end - p).dot(t));
        let at = |k: usize| k as f64 / CROSSING_STEPS as f64;
        let mut before = ahead(0.0)?;
        for k in 1..=CROSSING_STEPS {
            let after = ahead(at(k))?;
            if before >= 0.0 && after < 0.0 {
                let (mut lo, mut hi) = (at(k - 1), at(k));
                for _ in 0..50 {
                    let mid = 0.5 * (lo + hi);
                    if ahead(mid)? >= 0.0 { lo = mid } else { hi = mid }
                }
                stop = Some(total + lo * length);
            }
            before = after;
        }
        total += length;
    }
    stop.filter(|s| total > 0.0 && *s < total).map(|s| (s, total))
}

/// [`sweep_refused`] for `scx_paths::sweep_point_path`.
fn path_sweep_refused(e: &scx_paths::PathSweepCause) -> BackendError {
    match e {
        scx_paths::PathSweepCause::Make(m) => sweep_refused("scx_paths::sweep_point_path", m),
        e => refused("scx_paths::sweep_point_path", format!("{e:?}")),
    }
}

/// SolidCraft's least crossing angle of a parallel profile's path with its plane (5°), and least
/// sine between the path and an orientation direction (1e-3): scx takes them as the caller's.
const LEAST_CROSSING: f64 = 5.0 * std::f64::consts::PI / 180.0;
const LEAST_SINE: f64 = 1e-3;

/// A rail polyline as scx's rail.
fn rail(points: &[solidcraft_kernel_api::Vec3]) -> Result<scx_make::Rail, BackendError> {
    match points {
        [a, b] => Ok(scx_make::Rail::Line { from: p3(*a), to: p3(*b) }),
        _ if points.len() > 2 => {
            // A polyline: the degree-1 NURBS curve through its points, on their chord lengths.
            let mut at = vec![0.0];
            for w in points.windows(2) {
                if let [a, b] = w {
                    let step = (v3(*b) - v3(*a)).length();
                    at.push(at.last().copied().unwrap_or(0.0) + step);
                }
            }
            let total = at.last().copied().unwrap_or(0.0);
            if !(total > 0.0 && total.is_finite()) {
                return Err(BackendError::Invalid("scx: a rail of no length".into()));
            }
            let mut knots = vec![0.0];
            knots.extend(at.iter().map(|t| t / total));
            knots.push(1.0);
            let knots = scx_nurbs::KnotVector::new(1, knots).map_err(|e| refused("scx_nurbs::KnotVector::new (a polyline rail)", e))?;
            let curve = scx_nurbs::NurbsCurve::new(knots, points.iter().map(|p| [p.x, p.y, p.z]).collect(), None)
                .map_err(|e| refused("scx_nurbs::NurbsCurve::new (a polyline rail)", e))?;
            Ok(scx_make::Rail::Nurbs(Arc::new(curve)))
        }
        _ => Err(BackendError::Invalid("scx: a rail needs two points at least".into())),
    }
}

/// How the sweep places its profile, as scx's frame.
pub(crate) fn path_frame(options: &solidcraft_kernel_api::SweepOptions) -> Result<scx_make::PathFrame, BackendError> {
    if !options.rails.is_empty() {
        let rails = match options.rails.as_slice() {
            [a] => scx_make::Rails::One(rail(a)?),
            [a, b] => scx_make::Rails::Two(rail(a)?, rail(b)?),
            _ => return Err(BackendError::Invalid(format!("scx: a sweep takes one or two rails, not {}", options.rails.len()))),
        };
        if options.twist != 0.0 || options.scale != 1.0 || options.orientation != SweepOrientation::Perpendicular {
            return Err(unported(
                Gap::SweepFrames,
                "scx_make::PathFrame holds rails or shape laws, never both: rails with a twist, an end scale or an orientation",
            ));
        }
        let fit = match options.rail_fit {
            solidcraft_kernel_api::RailFit::Scale | solidcraft_kernel_api::RailFit::LeaningWarp => scx_make::RailFit::Scale,
            solidcraft_kernel_api::RailFit::Stretch => scx_make::RailFit::Stretch,
        };
        return Ok(scx_make::PathFrame::Railed { rails, fit });
    }
    let orientation = match options.orientation {
        SweepOrientation::Perpendicular => scx_make::Orientation::Perpendicular,
        SweepOrientation::Parallel => scx_make::Orientation::Parallel { least_crossing: LEAST_CROSSING },
        SweepOrientation::Direction(d) => scx_make::Orientation::Direction {
            along: v3(d).normalized().ok_or_else(|| BackendError::Invalid("scx: an orientation direction of no length".into()))?,
            least_sine: LEAST_SINE,
        },
    };
    Ok(scx_make::PathFrame::Shaped(scx_make::Shape { orientation, twist: options.twist, end_scale: options.scale }))
}

pub(crate) fn sweep(
    k: &ScxKernel,
    plane: &Plane,
    region: &Region2,
    path: &[PathSpan],
    options: &solidcraft_kernel_api::SweepOptions,
) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
    let _ = k;
    Some(sweep_joined(plane, region, &[], path, options))
}

/// [`sweep`] with each run of the region's segments that `joins` joins swept into one wall
/// (`scx_make::sweep_joined` along lines and arcs, `scx_paths::sweep_point_path_joined` on a
/// free-form path): `joins[l][i]` true where segment `i` of loop `l` (outer loop first, then the
/// holes, as the region holds them) goes on the curve of the one before it. Empty `joins` is
/// [`sweep`].
pub(crate) fn sweep_joined(
    plane: &Plane,
    region: &Region2,
    joins: &[Vec<bool>],
    path: &[PathSpan],
    options: &solidcraft_kernel_api::SweepOptions,
) -> Result<Arc<dyn HeldBody>, BackendError> {
    if path.is_empty() || path.len() > 1000 {
        return Err(BackendError::Invalid("scx: the path needs 1…1000 segments".into()));
    }
    let frame_kind = path_frame(options)?;
    let exact = exact_pieces(path)?;
    // A profile drawn part way along the path under laws or rails (scx carries a plain one back
    // itself): carried back to the start as the sweep would carry it forward.
    let carried;
    let plane = match &exact {
        Some(pieces) if frame_kind != scx_make::PathFrame::Shaped(scx_make::Shape::PLAIN) => {
            let parallel = matches!(options.orientation, SweepOrientation::Parallel) && options.rails.is_empty();
            match carried_back(plane, region, pieces, parallel)? {
                Some(p) => {
                    carried = p;
                    &carried
                }
                None => plane,
            }
        }
        _ => plane,
    };
    let segs = path.iter().map(space_seg).collect::<Result<Vec<_>, _>>()?;
    let first = segs.first().ok_or_else(|| BackendError::Invalid("scx: the path has no first piece".into()))?;
    let start = first.start();
    let t0 = first.tangents().map(|(t, _)| t).ok_or_else(|| BackendError::Invalid("scx: the path has no direction at its start".into()))?;
    let n = normal(plane).ok_or_else(|| BackendError::Invalid("scx: the profile's plane is degenerate".into()))?;
    // The profile's frame: on its own plane, at the path's start where that lies on it (else the
    // start's foot on it), z its normal turned along the path (a parallel profile's as drawn).
    // scx carries a profile drawn beside the path, or tilted to it, from where it lies.
    let parallel = matches!(options.orientation, SweepOrientation::Parallel) && options.rails.is_empty();
    let foot = start - n * (start - section::world(plane, solidcraft_kernel_api::Vec2::ZERO)).dot(n);
    let z = if parallel || n.dot(t0) >= 0.0 { n } else { -n };
    let frame = frame_on(plane, foot, z, region.loops())?;
    with_cx(|cx| {
        let res = cx.doc.resolution();
        let profile = Into2::new(plane, &frame)?.region(region, true, res)?;
        let (joins, numbers) = (profile.built_joins(joins), profile.built_numbers()?);
        let (profile, joins) = (profile.drawn.region(), joins.as_slice());
        // Along lines and arcs where scx's exact sweep builds the walls: its faces by role name
        // the walls and caps.
        if let Some(pieces) = &exact {
            // The path read for this profile: scx smooths short bridge lines and near-tangent
            // joints only when it knows the profile's reach.
            let route = scx_make::sweep_path(pieces, profile, res).map_err(|e| refused("scx_make::sweep_path", e))?;
            if scx_make::has_walls(&route, &frame_kind, res) {
                let made = scx_make::sweep_joined(profile, joins, &frame, &route, &frame_kind, cx)
                    .map_err(|e| railed_refused("scx_make::sweep_joined", &e, &segs, &options.rails))?;
                crate::scx::warned::say_all("sweep", None, &made.warnings());
                return sweep_roles(&made.faces, &numbers).and_then(|roles| roles.held(made.body));
            }
        }
        // A free-form path, or laws or rails through corners: the skinned sweep, which gives no
        // faces by role (the body carries no history).
        let route = scx_paths::PointPath { pieces: vec![scx_paths::PathPiece::Segs(segs.clone())] };
        let mut budget = crate::scx::budget();
        let made = scx_paths::sweep_point_path_with(profile, joins, &frame, &route, &frame_kind, scx_paths::SweepFold::Allow, cx, &mut budget)
            .map_err(|e| match &e {
                scx_paths::PathSweepCause::Make(m) => railed_refused("scx_paths::sweep_point_path", m, &segs, &options.rails),
                e => path_sweep_refused(e),
            })?;
        crate::scx::warned::say_all("sweep", None, &made.warnings());
        if made.faces.folds.is_empty() {
            return Ok(held(ScxBody::hold(made.body)));
        }
        let mut body = ScxBody::hold(made.body.clone());
        body.folded = Some(Arc::new(made));
        Ok(held(body))
    })
}

/// Steps a path piece is read at to find where it crosses the profile's plane.
const CROSSING_STEPS: usize = 64;

/// `plane` carried back to the path's start, where the profile's plane misses the start but the
/// path crosses it: from the crossing nearest the profile's middle (the mean of its segments'
/// middles), by the inverse of the path's rotation-minimising turn there (only moved, for a
/// `parallel` profile). The sweep from the start then passes through the profile where it was
/// drawn, as scx's own plain sweep carries a profile back (`scx_make::sweep`). `None` where the
/// plane holds the start, or the path never crosses it.
fn carried_back(plane: &Plane, region: &Region2, pieces: &[scx_make::Piece], parallel: bool) -> Result<Option<Plane>, BackendError> {
    let res = scx_num::units::Resolution::DEFAULT;
    let path = scx_make::Path::new(pieces, res).map_err(|e| refused("scx_make::Path::new", e))?;
    let n = normal(plane).ok_or_else(|| BackendError::Invalid("scx: the profile's plane is degenerate".into()))?;
    let o = section::world(plane, solidcraft_kernel_api::Vec2::ZERO);
    let station = |f: f64| -> Result<scx_make::Station, BackendError> {
        scx_make::frames(&path, &[scx_make::Stop::At(f)])
            .map_err(|e| refused("scx_make::frames", format!("{e:?}")))?
            .into_iter()
            .next()
            .ok_or_else(|| BackendError::Failed("scx_make::frames gave no station".into()))
    };
    let height = |f: f64| station(f).map(|s| (s.at - o).dot(n));
    let start = station(0.0)?;
    let zone = res.zone().mm();
    if (start.at - o).dot(n).abs() <= zone {
        return Ok(None);
    }
    let mids: Vec<Point3> =
        region.loops().flat_map(|l| l.segs.iter()).map(|s| section::world(plane, solidcraft_geom::Seg2Geom::point_at(s, 0.5))).collect();
    if mids.is_empty() {
        return Ok(None);
    }
    let mut sum = XVec3::ZERO;
    for m in &mids {
        sum += *m - Point3::ORIGIN;
    }
    let centre = Point3::ORIGIN + sum * (1.0 / mids.len() as f64);
    let steps = CROSSING_STEPS * pieces.len();
    let mut best: Option<(f64, f64)> = None;
    let mut lo_h = height(0.0)?;
    for i in 0..steps {
        let (mut lo, mut hi) = (i as f64 / steps as f64, (i + 1) as f64 / steps as f64);
        let hi_h = height(hi)?;
        let (h0, h1) = (lo_h, hi_h);
        lo_h = hi_h;
        if h0 * h1 > 0.0 || (h0 == 0.0 && i > 0) {
            continue;
        }
        let rising = h0 < h1;
        for _ in 0..60 {
            let mid = 0.5 * (lo + hi);
            if (height(mid)? < 0.0) == rising {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let f = 0.5 * (lo + hi);
        let d = station(f)?.at.distance(centre);
        if best.is_none_or(|(_, b)| d < b) {
            best = Some((f, d));
        }
    }
    let Some((f, _)) = best else { return Ok(None) };
    let st = station(f)?;
    let back = if parallel { scx_make::Rotation::IDENTITY } else { st.turn.inverse() };
    let origin = start.at + back.apply(o - st.at);
    let v = |x: XVec3| solidcraft_kernel_api::Vec3::new(x.x, x.y, x.z);
    Ok(Some(Plane {
        origin: v(origin - Point3::ORIGIN),
        x: v(back.apply(XVec3::new(plane.x.x, plane.x.y, plane.x.z))),
        y: v(back.apply(XVec3::new(plane.y.x, plane.y.y, plane.y.z))),
    }))
}

/// The roles of an exact sweep's faces: the caps, and each wall from its profile segment.
/// The profile segments that segment `s` of loop `l` of the region scx swept was made from
/// ([`crate::scx::ops::profile::PlannedDrawn::built_numbers`]).
fn segment_numbers(numbers: &[Vec<Vec<usize>>], l: usize, s: usize) -> Result<&[usize], BackendError> {
    let of = numbers.get(l).and_then(|l| l.get(s)).map(Vec::as_slice);
    of.ok_or_else(|| BackendError::Failed(format!("scx: a sweep wall of segment {s} of loop {l}, which the profile has not")))
}

fn sweep_roles(faces: &scx_make::SweepFaces, numbers: &[Vec<Vec<usize>>]) -> Result<Roles, BackendError> {
    let mut roles = Roles::default();
    // A cap a bend or a union splits is several faces, each the cap (PF3238).
    for &f in &faces.start {
        roles.cap(Some(f), false);
    }
    for &f in &faces.end {
        roles.cap(Some(f), true);
    }
    for piece in &faces.walls {
        for (l, walls) in piece.iter().enumerate() {
            for (s, wall) in walls.iter().enumerate() {
                // A buried wall (a bend's inside past its axis) has no face of the body; a
                // split or a bend cut's pieces (WHV1) are each a face named by the segment.
                for f in wall.faces() {
                    roles.walls(f, segment_numbers(numbers, l, s)?);
                }
            }
        }
    }
    // Faces made at corners (PF1706): what is left of a lead is its segment's wall; a face on
    // the mitre plane is the corner's, not a cap (the caps are `start` and `end` alone).
    for corner in &faces.corners {
        for (l, leads) in corner.leads.iter().enumerate() {
            for (s, lead) in leads.iter().enumerate() {
                for &f in lead {
                    roles.walls(f, segment_numbers(numbers, l, s)?);
                }
            }
        }
        for &f in &corner.mitre {
            roles.corner(f);
        }
    }
    Ok(roles)
}

pub(crate) fn sweep_helix(
    k: &ScxKernel,
    plane: &Plane,
    region: &Region2,
    helix: &solidcraft_kernel_api::Helix<'_>,
) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
    let _ = k;
    Some(helix_on_scx(plane, region, helix))
}

fn helix_on_scx(plane: &Plane, region: &Region2, helix: &solidcraft_kernel_api::Helix<'_>) -> Result<Arc<dyn HeldBody>, BackendError> {
    let n = normal(plane).ok_or_else(|| BackendError::Invalid("scx: the profile's plane is degenerate".into()))?;
    if !(helix.turns.is_finite() && helix.turns > 0.0 && helix.pitch.is_finite()) {
        return Err(BackendError::Invalid("scx: helix: the turns must be above 0 and the pitch finite".into()));
    }
    let law = match helix.law {
        None => Vec::new(),
        Some(law) => law.iter().map(|&(turn, offset)| scx_make::LawPoint { turn, offset }).collect(),
    };
    let motion = scx_make::Screw { pitch: helix.pitch, turns: helix.turns, law };
    let axis = scx_make::ScrewAxis { origin: p3(helix.origin), direction: v3(helix.axis) };
    // Solidcore sweeps the region's outer loop alone.
    let outer = [&region.outer];
    let frame = frame_on(plane, section::world(plane, solidcraft_kernel_api::Vec2::ZERO), n, outer)?;
    with_cx(|cx| {
        let res = cx.doc.resolution();
        let profile = Into2::new(plane, &frame)?.region(region, false, res)?;
        // `scx_make::screw` takes no joins: the parts of a halved cubic are a wall each.
        let numbers = profile.built_numbers()?;
        let made = scx_make::screw(profile.drawn.region(), &frame, axis, &motion, cx).map_err(|e| match e {
            e @ scx_make::MakeError::Refused(scx_make::Refusal::Screw(scx_make::ScrewFault::TooFine { .. })) => {
                refused("scx_make::screw", format!("{}: {e}", crate::SCREW_TOO_FINE))
            }
            e => refused("scx_make::screw", e),
        })?;
        crate::scx::warned::say_all("helix", None, &made.warnings());
        let mut roles = Roles::default();
        for f in &made.faces.start {
            roles.cap(Some(*f), false);
        }
        for f in &made.faces.end {
            roles.cap(Some(*f), true);
        }
        for (l, segs) in made.faces.walls.iter().enumerate() {
            if l > 0 {
                return Err(BackendError::Failed("scx: a screw wall of a hole the profile was not given".into()));
            }
            for (s, faces) in segs.iter().enumerate() {
                for f in faces {
                    roles.walls(*f, segment_numbers(&numbers, l, s)?);
                }
            }
        }
        roles.held_as(ScxBody::hold(made.body))
    })
}

/// A section loop on its plane as an scx loft section, in the plane's own frame (z its normal).
fn loft_section(plane: &Plane, lp: &Loop2) -> Result<scx_make::loft::Section, BackendError> {
    let n = normal(plane).ok_or_else(|| BackendError::Invalid("scx: a section's plane is degenerate".into()))?;
    let frame: Frame = frame_on(plane, section::world(plane, solidcraft_kernel_api::Vec2::ZERO), n, [lp])?;
    Ok(scx_make::loft::Section::new(frame, Into2::new(plane, &frame)?.segments(lp)?))
}

/// The walls of a loft by the section segments each runs over (`LoftFaces::sources`,
/// `sources[k][j]` for wall `j` on section `k`), numbered section after section as solidcore's
/// history numbers them: a wall names every segment it came from on every section.
fn loft_walls(roles: &mut Roles, walls: &[FaceId], sources: &[Vec<Vec<usize>>], counts: &[usize]) -> Result<(), BackendError> {
    if sources.len() != counts.len() {
        return Err(BackendError::Failed(format!("scx loft: sources for {} sections of {}", sources.len(), counts.len())));
    }
    for (j, f) in walls.iter().enumerate() {
        let mut base = 0;
        for (on, c) in sources.iter().zip(counts) {
            let segs = on.get(j).ok_or_else(|| BackendError::Failed(format!("scx loft: no sources for wall {j}")))?;
            for s in segs {
                roles.wall(*f, base + s);
            }
            base += c;
        }
    }
    Ok(())
}

pub(crate) fn loft_regions(k: &ScxKernel, sections: &[(Plane, Region2)]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
    if sections.iter().any(|(_, r)| !r.holes.is_empty()) {
        return Some(Err(unported(Gap::LoftHoles, "a loft through sections with holes")));
    }
    let loops: Vec<(Plane, Loop2)> = sections.iter().map(|(p, r)| (*p, r.outer.clone())).collect();
    loft(k, &loops, &[], solidcraft_kernel_api::RailFit::Scale)
}

/// Guide rail polylines as scx's rails, and the tolerance a railed loft is held to.
fn loft_rails(rails: &[Vec<solidcraft_kernel_api::Vec3>], first: &Plane) -> Result<Vec<scx_nurbs::NurbsCurve<3>>, BackendError> {
    rails.iter().map(|r| crate::loft_shape::rail_curve(r, Some(first)).map_err(|e| BackendError::Invalid(e.to_string()))).collect()
}

fn rail_fit(fit: solidcraft_kernel_api::RailFit) -> scx_make::RailFit {
    match fit {
        solidcraft_kernel_api::RailFit::Scale | solidcraft_kernel_api::RailFit::LeaningWarp => scx_make::RailFit::Scale,
        solidcraft_kernel_api::RailFit::Stretch => scx_make::RailFit::Stretch,
    }
}

pub(crate) fn loft_to_point(
    k: &ScxKernel,
    plane: &Plane,
    section: &Loop2,
    apex: solidcraft_kernel_api::Vec3,
    rails: &[Vec<solidcraft_kernel_api::Vec3>],
    fit: solidcraft_kernel_api::RailFit,
) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
    let _ = k;
    Some((|| {
        let s = loft_section(plane, section)?;
        let rails = loft_rails(rails, plane)?;
        let made = if rails.is_empty() {
            with_cx(|cx| scx_make::loft::loft_to_point(&[s], p3(apex), scx_make::loft::LoftEnd::Free, cx))
                .map_err(|e| loft_refused("scx_make::loft::loft_to_point", e, 1))?
        } else {
            let size = crate::loft_shape::sections_size([(plane, section.segs.as_slice())]);
            let rules = crate::loft_shape::rules_along(crate::loft_shape::rules_of(false, false), fit);
            crate::loft_shape::along_rails(size, |tolerance, cx| {
                scx_make::loft::loft_rails_to_point_by(core::slice::from_ref(&s), p3(apex), &rails, rail_fit(fit), tolerance, rules, cx)
            })
            .map_err(|e| loft_refused("scx_make::loft::loft_rails_to_point", e, 1))?
        };
        crate::validation::loft_warnings(&made.warnings());
        let mut roles = Roles::default();
        roles.cap(made.faces.start, false);
        roles.cap(made.faces.end, true);
        loft_walls(&mut roles, &made.faces.walls, &made.faces.sources, &[section.segs.len()])?;
        roles.held(made.body)
    })())
}

pub(crate) fn loft_to_point_tangent(
    k: &ScxKernel,
    plane: &Plane,
    section: &Loop2,
    apex: solidcraft_kernel_api::Vec3,
) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
    let _ = k;
    Some((|| {
        let s = loft_section(plane, section)?;
        with_cx(|cx| {
            let made =
                scx_make::loft::loft_to_point_tangent(&s, p3(apex), cx).map_err(|e| loft_refused("scx_make::loft::loft_to_point_tangent", e, 1))?;
            crate::validation::loft_warnings(&made.warnings());
            let mut roles = Roles::default();
            roles.cap(made.faces.start, false);
            roles.cap(made.faces.end, true);
            loft_walls(&mut roles, &made.faces.walls, &made.faces.sources, &[section.segs.len()])?;
            roles.held(made.body)
        })
    })())
}

pub(crate) fn loft(
    k: &ScxKernel,
    sections: &[(Plane, Loop2)],
    rails: &[Vec<solidcraft_kernel_api::Vec3>],
    fit: solidcraft_kernel_api::RailFit,
) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
    let _ = k;
    Some((|| {
        let made_sections = sections.iter().map(|(p, l)| loft_section(p, l)).collect::<Result<Vec<_>, _>>()?;
        let rails = match sections.first() {
            Some((first, _)) => loft_rails(rails, first)?,
            None => Vec::new(),
        };
        // Free ends: no angle for the rule to hold.
        let rules = crate::loft_shape::rules_along(crate::loft_shape::rules_of(false, false), fit);
        let how = crate::loft_shape::loft_by(crate::LoftAngleRule::AlongEnd).with_rules(rules);
        let size = crate::loft_shape::sections_size(sections.iter().map(|(p, l)| (p, l.segs.as_slice())));
        crate::loft_rails_pass::refuse(&made_sections, &how, &rails, fit, crate::loft_shape::rails_together(size))?;
        let made = if rails.is_empty() {
            // The sections carry no joins here: each matched piece skinned at its own
            // parameter, as solidcore's plain skin (`smlib_sweeps::loft`) builds it.
            with_cx(|cx| scx_make::loft::loft_piecewise(&made_sections, cx))
                .map_err(|e| loft_refused("scx_make::loft::loft_piecewise", e, sections.len()))?
        } else {
            crate::loft_shape::along_rails(size, |tolerance, cx| {
                scx_make::loft::loft_rails(&made_sections, &how, &rails, rail_fit(fit), tolerance, cx)
            })
            .map_err(|e| loft_refused("scx_make::loft::loft_rails", e, sections.len()))?
        };
        crate::validation::loft_warnings(&made.warnings());
        let mut roles = Roles::default();
        roles.cap(made.faces.start, false);
        roles.cap(made.faces.end, true);
        let counts: Vec<usize> = sections.iter().map(|(_, l)| l.segs.len()).collect();
        loft_walls(&mut roles, &made.faces.walls, &made.faces.sources, &counts)?;
        roles.held(made.body)
    })())
}

/// The planar `region` of `plane` swept along the 3D sketch path `path`
/// (`scx_paths::sweep_point_path`): its splines as scx's Catmull-Rom splines, its polylines as
/// lines, its exact spans as scx's path pieces. scx gives no faces by role here, so the body
/// carries no history.
pub(crate) fn sweep_points(
    plane: &Plane,
    region: &Region2,
    path: &solidcraft_kernel_api::PointPath,
    options: &solidcraft_kernel_api::SweepOptions,
) -> Result<Arc<dyn HeldBody>, BackendError> {
    use solidcraft_kernel_api::PointPiece;
    let mut route = scx_paths::PointPath::default();
    for piece in &path.pieces {
        route.pieces.push(match piece {
            PointPiece::Polyline(points) => scx_paths::PathPiece::Polyline(points.iter().map(|p| p3(*p)).collect()),
            PointPiece::Spline { fit, reversed } => scx_paths::PathPiece::Spline { fit: fit.iter().map(|p| p3(*p)).collect(), reversed: *reversed },
            PointPiece::Spans(spans) => scx_paths::PathPiece::Segs(spans.iter().map(space_seg).collect::<Result<_, _>>()?),
        });
    }
    let frame_kind = path_frame(options)?;
    let n = normal(plane).ok_or_else(|| BackendError::Invalid("scx: the profile's plane is degenerate".into()))?;
    let origin = section::world(plane, solidcraft_kernel_api::Vec2::ZERO);
    let frame = frame_on(plane, origin, n, region.loops())?;
    with_cx(|cx| {
        let res = cx.doc.resolution();
        let profile = Into2::new(plane, &frame)?.region(region, true, res)?;
        let mut budget = crate::scx::budget();
        let made =
            scx_paths::sweep_point_path_joined(profile.drawn.region(), &profile.built_joins(&[]), &frame, &route, &frame_kind, cx, &mut budget)
                .map_err(|e| path_sweep_refused(&e))?;
        crate::scx::warned::say_all("sweep", None, &made.warnings());
        Ok(held(ScxBody::hold(made.body)))
    })
}
