//! The half of a sphere a tool run along a travel ends on, as a sheet's section (not upstream,
//! #23669): a straight line along a travel meets a sphere twice, once going into the solid ball
//! and once coming out of it. A tool run along the travel and cut at the sphere ends where it
//! crosses the sphere the way it does at a point picked on it. The hemisphere facing that way,
//! its rim carried on as a cylinder of the sphere's radius along the travel, is a sheet such a
//! line meets once at most: the cup facing back the way the travel comes, its skirt run on ahead,
//! where the line goes in; the cup facing ahead, its skirt run back, where it comes out.
//!
//! [`sphere_crossing`] reads which crossing a point of the sphere is, [`offset_radius`] the radius
//! of the sphere a To offset past that crossing ends on, [`end_sphere`] that sphere as the tool
//! ends on it, [`cup_point`] where a line along the travel meets it, [`facing_cup`] the cup's
//! section, to be revolved about the travel through the centre, and [`fit_sphere`] the sphere
//! nearest points of a face that may be one.
//!
//! **Tolerance.** Two surfaces closer than the intersection tolerance of the bodies they belong to
//! (the sum of their zone tolerances, [`pair_tolerance`]) may be one surface to a boolean of those
//! bodies, or not: whether a boolean tells a shell that thin from the face depends on the side and
//! the thickness, not on one number. No offset is refused for its size here; the caller builds the
//! end and checks what it built exactly: against the same boolean of the bodies enlarged until
//! the end lies clear of the tolerance ([`check_scale`]), by volume ([`volumes_agree`]) and by
//! its faces on the end's sphere, never at sample points. A face of free form is a sphere to it
//! only where its control net proves it within the tolerance everywhere
//! ([`sphere_deviation_bound`]). An offset sphere whose radius is
//! within the tolerance of a round side of the tool about the same line (a circle of the profile
//! whose axis is within the tolerance of the line through the sphere's centre along the travel)
//! meets that side all along a band, not across it: it is the sphere about that side's own axis of
//! that side's radius, which ends the side tangentially on its rim ([`end_sphere`]).

use crate::curve::from_parameters::{approx_tolerance, zone_tolerance};
use crate::geom::vector3d::{Point3, Vec3};
use crate::math::{HALF_PI, PI};

/// How near the rim seen along the travel a point of the sphere may lie, as a fraction of the
/// radius measured along the travel from the plane through the centre square to it, before it is
/// taken to lie on the rim. A pick there is on neither crossing, and goes to the one further
/// along the travel: coming out of the ball (as a tie between a line's meetings goes ahead).
pub const ON_RIM: f64 = 1.0e-9;

/// Whether the point `near` of the sphere about `center` of `radius` lies where a line along
/// `travel` (any length) comes out of the ball (`true`) or goes into it (`false`): ahead of the
/// plane through the centre square to the travel, or behind it. A point on the rim, within
/// [`ON_RIM`] of the radius of that plane, comes out (the crossing further along the travel), so
/// the answer runs on without a gap from one side of the rim. `None` for a travel of no length or
/// a value or radius that is not finite (or not positive).
#[must_use]
pub fn sphere_crossing(center: Point3, radius: f64, near: Point3, travel: Vec3) -> Option<bool> {
    if !(radius.is_finite() && radius > 0.0) {
        return None;
    }
    let t = travel.unitize().ok()?;
    let along = (near - center).dot(t);
    if !along.is_finite() {
        return None;
    }
    Some(along >= -ON_RIM * radius)
}

/// The radius of the sphere `offset` past the sphere of `radius` along the travel at the crossing
/// `leaving` ([`sphere_crossing`]), a negative offset that far short of it: past the crossing
/// where a line comes out of the ball lies outside it (a larger radius), past the one where it
/// goes in lies inside it (a smaller one). `None` where that sphere has no size (the offset
/// reaches the centre or beyond) or a value is not finite.
#[must_use]
pub fn offset_radius(radius: f64, offset: f64, leaving: bool) -> Option<f64> {
    let r = if leaving {
        radius + offset
    } else {
        radius - offset
    };
    (r.is_finite() && r > 0.0 && radius.is_finite()).then_some(r)
}

/// The intersection tolerance of two bodies whose records state the (intersection) tolerances `a`
/// and `b`: the sum of their zone tolerances, half of each
/// ([`crate::curve::from_parameters::zone_tolerance`]); `2e-5` for two bodies at the kernel's
/// default. The tolerance [`end_sphere`] and [`coaxial_round`] work at.
#[must_use]
pub fn pair_tolerance(a: f64, b: f64) -> f64 {
    zone_tolerance(a) + zone_tolerance(b)
}

/// Why a To offset from a sphere has no end ([`end_sphere`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EndRefused {
    /// The offset reaches the centre of the sphere or beyond it: the sphere it ends on has no size.
    NoSize,
    /// A value is not finite, or the radius or tolerance is not positive.
    Unusable,
}

/// A round side of a tool about the line through a sphere's centre along the travel
/// ([`coaxial_round`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Round {
    /// The side's radius.
    pub radius: f64,
    /// From the sphere's centre to the side's axis, square to the travel: no longer than the
    /// tolerance the side was found coaxial at.
    pub shift: Vec3,
}

/// The sphere a tool ends on ([`end_sphere`]): about the sphere's centre moved by `shift`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct End {
    /// Its radius.
    pub radius: f64,
    /// From the sphere's centre to its centre: zero, or a round side's [`Round::shift`].
    pub shift: Vec3,
}

/// The sphere a tool ends on `offset` past the sphere of `radius` at the crossing `leaving`
/// ([`offset_radius`]), at the intersection tolerance `tolerance` of the tool and the body the
/// sphere bounds (the module's **Tolerance**): that sphere, or refused for an offset that leaves
/// no sphere ([`EndRefused::NoSize`]). `rounds` are the tool's round sides about the line through
/// the sphere's centre along the travel ([`coaxial_round`]): an offset sphere whose radius is
/// within the tolerance of one of them (the nearest) meets that side all along a band, and is
/// that side's sphere instead, of its radius about its own axis (moved by its [`Round::shift`],
/// less than the tolerance), so the side ends on its rim tangentially however the radius falls
/// about it and wherever within the tolerance its axis lies. Otherwise the end is the offset
/// sphere itself, about the centre. No offset is refused for being short: a shell thinner than
/// the tolerance is built and checked by the caller.
///
/// # Errors
/// [`EndRefused`], as above.
pub fn end_sphere(
    radius: f64,
    offset: f64,
    leaving: bool,
    tolerance: f64,
    rounds: &[Round],
) -> Result<End, EndRefused> {
    if !(radius.is_finite() && radius > 0.0 && tolerance.is_finite() && tolerance > 0.0) {
        return Err(EndRefused::Unusable);
    }
    if !offset.is_finite() {
        return Err(EndRefused::Unusable);
    }
    let r = offset_radius(radius, offset, leaving).ok_or(EndRefused::NoSize)?;
    let side = rounds
        .iter()
        .copied()
        .filter(|s| s.radius.is_finite() && (s.radius - r).abs() < tolerance)
        .min_by(|a, b| (a.radius - r).abs().total_cmp(&(b.radius - r).abs()));
    Ok(side.map_or(
        End {
            radius: r,
            shift: Vec3::ZERO,
        },
        |s| End {
            radius: s.radius,
            shift: s.shift,
        },
    ))
}

/// The round side on the cylinder of `radius` about the line through `origin` along `axis` when
/// that line is the one through `center` along `travel` within `tolerance` over `reach` (the
/// length of the tool along it): its axis within the tolerance of the centre and turned from the
/// travel by less than the tolerance over the reach. Its [`Round::shift`] is from the centre to
/// the foot of the axis there, square to the travel. `None` otherwise, or for a value that is not
/// finite or a direction of no length.
#[must_use]
pub fn coaxial_round(
    center: Point3,
    travel: Vec3,
    origin: Point3,
    axis: Vec3,
    radius: f64,
    reach: f64,
    tolerance: f64,
) -> Option<Round> {
    if !(radius.is_finite() && radius > 0.0 && reach.is_finite() && tolerance.is_finite()) {
        return None;
    }
    let (t, a) = (travel.unitize().ok()?, axis.unitize().ok()?);
    let foot = origin + a * (center - origin).dot(a);
    let across = foot - center;
    let shift = across - t * across.dot(t);
    let off = shift.length();
    let turn = t.cross(a).length() * reach;
    (off.is_finite() && off <= tolerance && turn <= tolerance).then_some(Round { radius, shift })
}

/// Where the line through `through` along `travel` meets the sphere about `center` of `radius` at
/// the crossing `leaving` ([`sphere_crossing`]): coming out of the ball (the meeting further along
/// the travel) or going into it. `None` where the line misses the sphere (or only touches it), for
/// a travel of no length or a value that is not finite.
#[must_use]
pub fn cup_point(
    center: Point3,
    radius: f64,
    through: Point3,
    travel: Vec3,
    leaving: bool,
) -> Option<Point3> {
    if !(radius.is_finite() && radius > 0.0) {
        return None;
    }
    let t = travel.unitize().ok()?;
    let w = through - center;
    let b = w.dot(t);
    let disc = b * b - (w.length_squared() - radius * radius);
    if !(disc.is_finite() && disc > 0.0) {
        return None;
    }
    let root = disc.sqrt();
    let s = if leaving { -b + root } else { -b - root };
    let q = through + t * s;
    (q.x.is_finite() && q.y.is_finite() && q.z.is_finite()).then_some(q)
}

/// The foot on the plane through `start` square to `travel` of the point `center`. `None` for a
/// travel of no length or a value that is not finite.
#[must_use]
pub fn foot_on_start(center: Point3, travel: Vec3, start: Point3) -> Option<Point3> {
    let t = travel.unitize().ok()?;
    let q = center + t * (start - center).dot(t);
    (q.x.is_finite() && q.y.is_finite() && q.z.is_finite()).then_some(q)
}

/// The point of the sphere about `center` of `radius` toward the middle `(lo + hi) / 2` of a
/// box: where to look for a point of a face on that sphere within the box. `None` for a middle
/// at the centre or a value that is not finite.
#[must_use]
pub fn toward_middle(center: Point3, radius: f64, lo: Point3, hi: Point3) -> Option<Point3> {
    let toward = (lo + hi) * 0.5 - center;
    let len = toward.length();
    if !(len.is_finite() && radius.is_finite()) || len <= 0.0 {
        return None;
    }
    let q = center + toward * (radius / len);
    (q.x.is_finite() && q.y.is_finite() && q.z.is_finite()).then_some(q)
}

/// Whether the point `p` lies in a body's material, given `foot`, the nearest point of the
/// body's boundary to it, and `normal`, the boundary's outward normal there: inside when the
/// normal points from `p` to the foot. Nothing of the boundary lies nearer `p` than the foot, so
/// the open ball about `p` that reaches it lies wholly on one side, however near `p` is: exact,
/// at any distance above rounding (`1e-12` of `scale`). `None` for a point that near the boundary,
/// a line to the foot more than 60 degrees off the normal (a foot on an edge, where the normal
/// is one face's), a normal of no length or a value that is not finite.
#[must_use]
pub fn inside_by_foot(p: Point3, foot: Point3, normal: Vec3, scale: f64) -> Option<bool> {
    let away = p - foot;
    let (dist, n) = (away.length(), normal.length());
    if !(dist.is_finite() && n.is_finite() && scale.is_finite())
        || dist <= 1e-12 * (1.0 + scale.abs())
        || n <= 0.0
    {
        return None;
    }
    let along = away.dot(normal) / (dist * n);
    (along.abs() >= 0.5).then_some(along < 0.0)
}

/// The sphere nearest points of a surface ([`fit_sphere`]) and how far they stray from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SphereFit {
    /// Its centre.
    pub center: Point3,
    /// Its radius: halfway between the nearest point's distance from the centre and the
    /// farthest's.
    pub radius: f64,
    /// The most any point strays from it: half the difference of those distances.
    pub deviation: f64,
}

/// The sphere through `points` (at least four, not all on a plane) in the least-squares sense of
/// `|p - c|² = r²` (linear in the centre and `r² - |c|²`, solved about the points' centroid), its
/// radius set halfway between the nearest and farthest point from that centre so the most any
/// point strays from it is least for it. `None` for fewer than four points, points on a plane or
/// a line, or a value that is not finite.
#[must_use]
pub fn fit_sphere(points: &[Point3]) -> Option<SphereFit> {
    if points.len() < 4 {
        return None;
    }
    let n = points.len() as f64;
    let mid = points.iter().fold(Vec3::ZERO, |acc, p| acc + *p) * (1.0 / n);
    // Normal equations of [2x 2y 2z 1] [c; k] = |x|² about the centroid.
    let mut m = [[0.0f64; 5]; 4];
    for p in points {
        let q = *p - mid;
        let row = [2.0 * q.x, 2.0 * q.y, 2.0 * q.z, 1.0];
        let rhs = [q.length_squared()];
        for (mi, ri) in m.iter_mut().zip(row) {
            for (mij, rj) in mi.iter_mut().zip(row.iter().chain(&rhs)) {
                *mij += ri * rj;
            }
        }
    }
    let x = solve4(m)?;
    let center = mid + Vec3::new(x[0], x[1], x[2]);
    let (lo, hi) = points.iter().fold((f64::INFINITY, 0.0f64), |(lo, hi), p| {
        let d = (*p - center).length();
        (lo.min(d), hi.max(d))
    });
    let radius = 0.5 * (lo + hi);
    let deviation = 0.5 * (hi - lo);
    (center.x.is_finite()
        && center.y.is_finite()
        && center.z.is_finite()
        && radius.is_finite()
        && radius > 0.0
        && deviation.is_finite())
    .then_some(SphereFit {
        center,
        radius,
        deviation,
    })
}

/// Length of the mean of the unit vectors of a uniform hemisphere: the axial coordinate averages
/// the integral from 0 to 1 of `z dz`, which is `1/2`.
const HEMISPHERE_MEAN: f64 = 0.5;

/// The most the midrange deviation ([`SphereFit::deviation`]) of a coarse sphere fit may be, at
/// intersection tolerance `tolerance`, before [`coarse_fit_rejects`] can refuse it.
///
/// [`approx_tolerance`] is a quarter of the intersection tolerance, so the limit is
/// `tolerance / approx_tolerance(1)`: four intersection tolerances, and sixteen approximation
/// tolerances. [`pair_tolerance`] of a record tolerance with itself is that intersection
/// tolerance. Points within `tolerance` of a sphere have distances from a centre `d` away from
/// the true centre differing from the true distances by at most `d`, so the midrange is at most
/// `tolerance + d`. Four intersection tolerances is that bound at a centre shift of three
/// tolerances. Dividing by [`approx_tolerance`] of a unit tolerance is multiplying by four, which
/// is exact for every finite `tolerance`. A non-finite tolerance has no finite limit, and a
/// deviation is never past that.
#[must_use]
pub fn coarse_deviation_limit(tolerance: f64) -> f64 {
    let quarter = approx_tolerance(1.0);
    if !(quarter.is_finite() && quarter > 0.0 && tolerance.is_finite()) {
        return f64::INFINITY;
    }
    tolerance / quarter
}

/// Whether a coarse fit centred at `center`, with midrange deviation `off`, is refused at
/// intersection tolerance `tolerance`.
///
/// Refused only when `off` is past [`coarse_deviation_limit`] and the samples surround `center`
/// at least as widely as a hemisphere: the mean of the unit vectors from `center` to the samples
/// has length at most `1/2` (the mean for a uniform hemisphere). A longer mean is a cap. There the
/// least-squares centre is weakly determined, so the midrange can pass any fixed factor of the
/// tolerance while every
/// sample stays within the tolerance of the true sphere; that is not a refusal. A sample on the
/// centre, or a value that is not finite, is not a refusal either. Surrounding the fitted centre
/// does not measure the distance to the true centre. The exact control-net bound
/// ([`sphere_deviation_bound`]) decides acceptance.
#[must_use]
pub fn coarse_fit_rejects(center: Point3, points: &[Point3], off: f64, tolerance: f64) -> bool {
    if !(off.is_finite() && tolerance.is_finite() && tolerance > 0.0) {
        return false;
    }
    if off <= coarse_deviation_limit(tolerance) {
        return false;
    }
    let Some(mean) = unit_mean_length(center, points) else {
        return false;
    };
    mean <= HEMISPHERE_MEAN
}

/// Length of the mean of the unit vectors from `center` to `points`. `None` when there is no
/// sample, a sample lies on `center`, or a length is not finite: the samples do not surround the
/// centre in a way this can judge.
fn unit_mean_length(center: Point3, points: &[Point3]) -> Option<f64> {
    let mut sum = Vec3::ZERO;
    let mut count = 0u32;
    for p in points {
        let d = *p - center;
        let len = d.length();
        if !(len.is_finite() && len > 0.0) {
            return None;
        }
        sum += d * (1.0 / len);
        count = count.saturating_add(1);
    }
    if count == 0 {
        return None;
    }
    let mean = sum * (1.0 / f64::from(count));
    let length = mean.length();
    length.is_finite().then_some(length)
}

/// Samples along one knot span when a sphere is proposed from a face's knots.
///
/// A sphere is fixed by four points, so four samples on a span propose one. The samples do not
/// decide the fit: the exact control-net bound ([`sphere_deviation_bound`]) does. This is not the
/// quarter in [`approx_tolerance`]: that ratio is [`coarse_deviation_limit`].
pub const SAMPLES_PER_SPAN: usize = 4;

/// How many intersection tolerances apart a To offset's end and the face it is offset from are
/// set for the boolean that checks the end ([`check_scale`]).
///
/// A boolean may treat two surfaces as one when they lie within one [`pair_tolerance`], and that
/// comparison is inclusive, so a gap of one tolerance does not separate them. The enlarged end and
/// face are ten pair-tolerances apart, which leaves nine pair-tolerances outside that band. For
/// two bodies at the kernel's record tolerance of `2e-5` mm, [`pair_tolerance`] is `2e-5` mm and
/// the enlarged gap is `2e-4` mm. Those nine tolerances are `1.8e-4` mm. Each body's approximation
/// tolerance is a quarter of its record tolerance ([`approx_tolerance`]), `5e-6` mm there, and the
/// two together are `1e-5` mm. Enlarging by at most [`MAX_CHECK_SCALE`] multiplies an ulp by that
/// factor. With `ε = f64::EPSILON` (`2^-52 ≈ 2.22e-16`), one ulp of a length `L` from the
/// enlargement centre is at most `1e4 L ε`. The `1.8e-4` mm margin stays above that ulp for `L`
/// below about `8.1e7` mm, which contains the default size class (0.5 to 500 mm,
/// `size_estimate_to_zone_tol_3d`).
pub const CHECK_CLEARANCE: f64 = 10.0;

/// The most [`check_scale`] enlarges the bodies by.
///
/// Enlarging by `S` multiplies a length's ulp by `S`. A length `L` from the enlargement centre
/// keeps the intersection tolerance `t` strictly resolved (`ulp(S L) < t`) while `S < t / (L ε)`,
/// where `ε = f64::EPSILON` (`2^-52 ≈ 2.22e-16`) and `ulp(x) ≤ ε |x|` for a normal `x`. At the
/// kernel's record tolerance `t = 2e-5` mm and `S = 1e4`, that is `L` below `9.007e6` mm for one ulp.
/// On the default size class (0.5 to 500 mm) the same tolerance is about `1.8e8` ulps of a
/// 500 mm length (`t / (L ε)`), and that is also the largest `S` that leaves one ulp there.
/// `1e4` is inside that bound.
pub const MAX_CHECK_SCALE: f64 = 1.0e4;

/// The factor two bodies are enlarged by, about any one point, so that two of their surfaces
/// `gap` apart lie [`CHECK_CLEARANCE`] intersection tolerances `tolerance` apart ([`pair_tolerance`],
/// which an enlargement keeps): `1` where they already do. A boolean of the enlarged bodies tells
/// the two surfaces apart, and its result enlarged is the result the bodies' own boolean must
/// have, so it checks that one exactly where the gap is within the tolerance. `None` where that
/// takes more than [`MAX_CHECK_SCALE`], for a gap that is not more than 0, or a value that is not
/// finite: such a gap cannot be checked.
#[must_use]
pub fn check_scale(gap: f64, tolerance: f64) -> Option<f64> {
    if !(gap.is_finite() && gap > 0.0 && tolerance.is_finite() && tolerance >= 0.0) {
        return None;
    }
    let s = (CHECK_CLEARANCE * tolerance / gap).max(1.0);
    (s <= MAX_CHECK_SCALE).then_some(s)
}

/// Whether a boolean of a body of volume `before` that built a body of volume `built` (0 for no
/// body) made the change `want - before` it must.
///
/// Mass properties are exact, by the divergence theorem on the closed boundary, apart from
/// rounding, so a missed shell disagrees by the whole change (a relative gap near 1) and is
/// rejected. Accepted is only a difference of at most `1e-6` of the intended change, plus
/// `1e-12` times the sum of the three volumes. The absolute term is about `4.5e3` ulps of each
/// volume (`1e-12` divided by `f64::EPSILON`, about `2.22e-16`). With three volumes each about
/// `V`, a missed shell fails once the change exceeds about `3e-12` of `V`. A linear error of
/// one intersection tolerance on a part of size `size` moves a volume by about
/// `3 * tolerance / size` relatively. The relative `1e-6` is wider than that for a part larger
/// than 60 mm (`3 * 2e-5 / 1e-6`) at the kernel's intersection tolerance of `2e-5` mm, and
/// tighter on a smaller part. Returns false for a value that is not finite.
#[must_use]
pub fn volumes_agree(before: f64, built: f64, want: f64) -> bool {
    let (got, must) = (built - before, want - before);
    let slack = 1e-6 * must.abs() + 1e-12 * (before.abs() + built.abs() + want.abs());
    got.is_finite() && must.is_finite() && (got - must).abs() <= slack
}

/// The most patches [`sphere_deviation_bound`] measures, its pieces split in halves among them.
pub const MAX_BOUND_PATCHES: usize = 1 << 16;

/// The most times [`sphere_deviation_bound`] halves a patch each way.
pub const MAX_BOUND_DEPTH: u32 = 16;

/// A bound on how far a B-spline surface strays from the sphere about `center` of `radius` over
/// its whole domain: the surface on `u_knots` by `v_knots` with homogeneous control points `net`
/// (`[x w, y w, z w, w]`, `net[i][j]` the `i`th along u and `j`th along v, every weight above 0).
/// Exact, not sampled: the surface is taken apart into its Bézier patches by knot insertion, and on
/// each `g = |S - c|² - r²` is the polynomial `G = |N - c w|² - r² w²` over `w²` (`N` the
/// homogeneous point, `w` its weight): `g` is an average of the ratios of `G`'s Bernstein
/// coefficients to those of `w²`, with weights not below 0, so the largest ratio bounds it; then
/// `|‖S - c‖ - r| = |g| / (‖S - c‖ + r)`, at most `|g| / (r + sqrt(r² - |g|))`. A patch whose
/// bound is above `enough` is split
/// in halves each way and its halves bounded (the coefficients close on the polynomial as the
/// patches shrink), at most [`MAX_BOUND_PATCHES`] in all and [`MAX_BOUND_DEPTH`] halvings deep;
/// the rounding of the coefficients is added. A patch corner (a point of the surface) further off
/// than `enough` ends the search with its distance. The value returned is then above `enough`,
/// or the largest patch's bound: at most `enough` proves the surface within it of the sphere
/// everywhere, above it that it is not, or not proven within. `None` for a net that is not a valid B-spline surface, a
/// weight not above 0, or a value that is not finite.
#[must_use]
pub fn sphere_deviation_bound(
    u_knots: &[f64],
    v_knots: &[f64],
    net: &[Vec<[f64; 4]>],
    center: Point3,
    radius: f64,
    enough: f64,
) -> Option<f64> {
    use crate::eval::query::bezier_spans;
    if !(radius.is_finite() && radius > 0.0 && enough.is_finite()) {
        return None;
    }
    let full = [f64::NEG_INFINITY, f64::INFINITY];
    // Each row along v in its Bézier pieces, then each piece's columns along u in theirs.
    let rows: Vec<Vec<Vec<Hom>>> = net
        .iter()
        .map(|row| {
            bezier_spans(v_knots, row, full).map(|s| s.into_iter().map(|(_, p)| p).collect())
        })
        .collect::<Option<_>>()?;
    let pieces_v = rows.first()?.len();
    let q1 = rows.first()?.first()?.len();
    if q1 < 2
        || rows
            .iter()
            .any(|r| r.len() != pieces_v || r.iter().any(|p| p.len() != q1))
    {
        return None;
    }
    let c = center;
    let mut budget = MAX_BOUND_PATCHES;
    let mut worst = 0.0f64;
    for j in 0..pieces_v {
        let cols: Vec<Vec<Vec<Hom>>> = (0..q1)
            .map(|k| {
                let col: Vec<Hom> = rows
                    .iter()
                    .map(|r| r.get(j).and_then(|p| p.get(k)).copied())
                    .collect::<Option<_>>()?;
                bezier_spans(u_knots, &col, full)
                    .map(|s| s.into_iter().map(|(_, p)| p).collect::<Vec<_>>())
            })
            .collect::<Option<_>>()?;
        let pieces_u = cols.first()?.len();
        let p1 = cols.first()?.first()?.len();
        if p1 < 2
            || cols
                .iter()
                .any(|c| c.len() != pieces_u || c.iter().any(|p| p.len() != p1))
        {
            return None;
        }
        for l in 0..pieces_u {
            // The patch about the centre: `N - c w`, `w`.
            let patch: Patch = (0..p1)
                .map(|a| {
                    (0..q1)
                        .map(|b| {
                            let h = *cols.get(b)?.get(l)?.get(a)?;
                            Some([
                                h[0] - c.x * h[3],
                                h[1] - c.y * h[3],
                                h[2] - c.z * h[3],
                                h[3],
                            ])
                        })
                        .collect::<Option<Vec<_>>>()
                })
                .collect::<Option<_>>()?;
            worst = worst.max(patch_bound(&patch, radius, enough, &mut budget, 0)?);
            if worst > enough {
                return Some(worst);
            }
        }
    }
    worst.is_finite().then_some(worst)
}

/// A homogeneous control point.
type Hom = [f64; 4];

/// A Bézier patch's homogeneous control points about the sphere's centre, `[a][b]` along u and v.
type Patch = Vec<Vec<Hom>>;

/// The binomial coefficient `n choose k`, as a float (`n` a spline's degree doubled, so small).
fn choose(n: usize, k: usize) -> f64 {
    (0..k).fold(1.0, |acc, i| acc * (n - i) as f64 / (i + 1) as f64)
}

/// [`sphere_deviation_bound`] on one patch, split in halves while its bound is above `enough`
/// and the budget lasts.
fn patch_bound(
    patch: &Patch,
    radius: f64,
    enough: f64,
    budget: &mut usize,
    depth: u32,
) -> Option<f64> {
    *budget = budget.checked_sub(1)?;
    let p = patch.len().checked_sub(1)?;
    let q = patch.first()?.len().checked_sub(1)?;
    if patch
        .iter()
        .flatten()
        .any(|h| !(h.iter().all(|x| x.is_finite()) && h[3] > 0.0))
    {
        return None;
    }
    // The corners are points of the surface: one further off than `enough` settles it.
    let corner = |h: Option<&Hom>| {
        h.map_or(0.0, |h| {
            ((Vec3::new(h[0], h[1], h[2]) * (1.0 / h[3])).length() - radius).abs()
        })
    };
    let (top, bottom) = (patch.first(), patch.last());
    let off = [
        corner(top.and_then(|r| r.first())),
        corner(top.and_then(|r| r.last())),
        corner(bottom.and_then(|r| r.first())),
        corner(bottom.and_then(|r| r.last())),
    ]
    .into_iter()
    .fold(0.0f64, f64::max);
    if off > enough {
        return Some(off);
    }
    let r2 = radius * radius;
    // G's and w²'s Bernstein coefficients, of degree (2p, 2q), and alongside them the sums of
    // G's terms' magnitudes, for the rounding.
    let (n, m) = (2 * p + 1, 2 * q + 1);
    let mut g = vec![0.0f64; n * m];
    let mut w2 = vec![0.0f64; n * m];
    let mut mag = vec![0.0f64; n * m];
    for (a, ra) in patch.iter().enumerate() {
        for (b, x) in ra.iter().enumerate() {
            for (a2, rb) in patch.iter().enumerate() {
                for (b2, y) in rb.iter().enumerate() {
                    let (i, j) = (a + a2, b + b2);
                    let f = choose(p, a) * choose(p, a2) / choose(2 * p, i)
                        * choose(q, b)
                        * choose(q, b2)
                        / choose(2 * q, j);
                    let dot = x[0] * y[0] + x[1] * y[1] + x[2] * y[2];
                    let ww = x[3] * y[3];
                    let k = i * m + j;
                    if let (Some(gk), Some(wk), Some(mk)) =
                        (g.get_mut(k), w2.get_mut(k), mag.get_mut(k))
                    {
                        *gk += f * (dot - r2 * ww);
                        *wk += f * ww;
                        *mk += f * (dot.abs() + r2 * ww);
                    }
                }
            }
        }
    }
    // `g = G / w² = Σ (G_k / W_k) W_k B_k / Σ W_k B_k`, an average of the `G_k / W_k` with
    // weights `W_k B_k >= 0` (every `W_k > 0`, the weights being): `|g| <= max |G_k| / W_k`. Each
    // coefficient sums at most `terms²` products of a few roundings each.
    let terms = ((p + 1) * (q + 1)) as f64;
    let ulps = 8.0 * (terms * terms + 4.0) * f64::EPSILON;
    let mut gb = 0.0f64;
    for ((gk, wk), mk) in g.iter().zip(&w2).zip(&mag) {
        let wk = wk * (1.0 - ulps);
        if wk.is_nan() || wk <= 0.0 {
            return None;
        }
        gb = gb.max((gk.abs() + ulps * mk) / wk);
    }
    // `x = |‖S - c‖ - r|` has `x (2r - x) <= x (‖S - c‖ + r) = |g|`, so
    // `x <= r - sqrt(r² - gb) = gb / (r + sqrt(r² - gb))` (`gb / r` past `r²`).
    let bound = gb / (radius + (r2 - gb).max(0.0).sqrt());
    if !bound.is_finite() {
        return None;
    }
    if bound <= enough || *budget < 4 || depth >= MAX_BOUND_DEPTH {
        return Some(bound);
    }
    let (lo, hi) = split_u(patch);
    let mut worst = 0.0f64;
    for half in [lo, hi] {
        let (left, right) = split_v(&half);
        for piece in [left, right] {
            worst = worst.max(patch_bound(&piece, radius, enough, budget, depth + 1)?);
            if worst > enough {
                return Some(worst);
            }
        }
    }
    Some(worst)
}

/// A Bézier control polygon split at its middle (de Casteljau): its two halves.
fn halves(c: &[Hom]) -> (Vec<Hom>, Vec<Hom>) {
    let mut row = c.to_vec();
    let (mut left, mut right) = (Vec::new(), Vec::new());
    while let (Some(&first), Some(&last)) = (row.first(), row.last()) {
        left.push(first);
        right.push(last);
        row = row
            .iter()
            .zip(row.iter().skip(1))
            .map(|(a, b)| {
                [
                    0.5 * (a[0] + b[0]),
                    0.5 * (a[1] + b[1]),
                    0.5 * (a[2] + b[2]),
                    0.5 * (a[3] + b[3]),
                ]
            })
            .collect();
    }
    right.reverse();
    (left, right)
}

/// A patch split at the middle of u.
fn split_u(patch: &Patch) -> (Patch, Patch) {
    let q1 = patch.first().map_or(0, Vec::len);
    let (mut lo, mut hi) = (vec![Vec::new(); patch.len()], vec![Vec::new(); patch.len()]);
    for b in 0..q1 {
        let col: Vec<Hom> = patch.iter().filter_map(|r| r.get(b).copied()).collect();
        let (l, h) = halves(&col);
        for (a, (x, y)) in l.into_iter().zip(h).enumerate() {
            if let (Some(rl), Some(rh)) = (lo.get_mut(a), hi.get_mut(a)) {
                rl.push(x);
                rh.push(y);
            }
        }
    }
    (lo, hi)
}

/// A patch split at the middle of v.
fn split_v(patch: &Patch) -> (Patch, Patch) {
    patch.iter().map(|r| halves(r)).unzip()
}

/// The solution of the 4x4 system in `m`'s first four columns with right side its fifth, by
/// elimination with partial pivoting. `None` where it is singular (a pivot not above 1e-12 of the
/// largest entry) or a value is not finite.
fn solve4(mut m: [[f64; 5]; 4]) -> Option<[f64; 4]> {
    let scale = m
        .iter()
        .flat_map(|r| r.iter().take(4))
        .fold(0.0f64, |a, v| a.max(v.abs()));
    if !(scale.is_finite() && scale > 0.0) {
        return None;
    }
    for col in 0..4 {
        // Gauss-Jordan: the row from `col` on largest in that column is the pivot.
        let pivot = m
            .iter()
            .enumerate()
            .skip(col)
            .max_by(|a, b| {
                let at = |r: &[f64; 5]| r.get(col).map_or(0.0, |v| v.abs());
                at(a.1).total_cmp(&at(b.1))
            })
            .map(|(i, _)| i)?;
        m.swap(col, pivot);
        let p = *m.get(col)?;
        let d = *p.get(col)?;
        if d.abs() <= 1e-12 * scale {
            return None;
        }
        for (i, row) in m.iter_mut().enumerate() {
            if i != col {
                let f = *row.get(col)? / d;
                for (v, pv) in row.iter_mut().zip(p) {
                    *v -= f * pv;
                }
            }
        }
    }
    let mut x = [0.0f64; 4];
    for (k, (xk, row)) in x.iter_mut().zip(&m).enumerate() {
        *xk = *row.get(4)? / *row.get(k)?;
    }
    x.iter().all(|v| v.is_finite()).then_some(x)
}

/// A cup's section, in the plane through `origin` spanned by `x` (the travel, unit) and `y`
/// (square to it, unit), revolved a full turn about the line through `origin` along `x`: the arc
/// about the origin of `radius` from angle `start` sweeping `sweep` (from the pole the tool ends
/// at to the rim at `(0, radius)`), then the line from `(0, radius)` to `(skirt, radius)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cup {
    /// The sphere's centre, the frame's origin.
    pub origin: Point3,
    /// The travel (unit), the axis the section is revolved about.
    pub x: Vec3,
    /// Square to `x` (unit), toward the section.
    pub y: Vec3,
    /// The sphere's radius.
    pub radius: f64,
    /// The arc's start angle in the frame: `0` (the pole ahead) or `PI` (the pole behind).
    pub start: f64,
    /// The arc's sweep from `start` to the rim: `HALF_PI` or `-HALF_PI`.
    pub sweep: f64,
    /// Where the skirt ends along `x`: on ahead (going in) or back (coming out), far enough to
    /// pass the box the cup was made for.
    pub skirt: f64,
}

/// The cup ending a tool on the sphere about `center` of `radius` run along `travel` (any
/// length) at the crossing `leaving` ([`sphere_crossing`]), its skirt reaching past the box
/// `box_min`..`box_max` (a tool's). The frame's `y` is the axis of `x`'s least size crossed out
/// of the travel, so a cup about a travel along a coordinate axis has its seam on a coordinate
/// plane. `None` for a travel of no length or a value or radius that is not finite (or not
/// positive).
#[must_use]
pub fn facing_cup(
    center: Point3,
    radius: f64,
    travel: Vec3,
    leaving: bool,
    box_min: Point3,
    box_max: Point3,
) -> Option<Cup> {
    if !(radius.is_finite() && radius > 0.0) {
        return None;
    }
    let x = travel.unitize().ok()?;
    let helper = if x.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let y = (helper - x * helper.dot(x)).unitize().ok()?;
    let reach = [box_min, box_max]
        .iter()
        .map(|q| (*q - center).length())
        .fold(0.0_f64, f64::max)
        * 2.0
        + 2.0 * radius
        + 1.0;
    if !reach.is_finite() {
        return None;
    }
    let (start, sweep, skirt) = if leaving {
        (0.0, HALF_PI, -reach)
    } else {
        (PI, -HALF_PI, reach)
    };
    Some(Cup {
        origin: center,
        x,
        y,
        radius,
        start,
        sweep,
        skirt,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: Point3 = Vec3::new(1.0, 2.0, 3.0);

    #[test]
    fn the_crossing_is_the_side_of_the_centre_the_point_lies_on() {
        let t = Vec3::new(-2.0, 0.0, 0.0);
        // Ahead of the centre along the travel (-x): the line comes out there.
        assert_eq!(sphere_crossing(C, 2.5, C - Vec3::X * 2.5, t), Some(true));
        assert_eq!(sphere_crossing(C, 2.5, C + Vec3::X * 2.5, t), Some(false));
        // On the rim, and a hair either side of it at the radius's scale.
        let rim = C + Vec3::Y * 2.5;
        assert_eq!(sphere_crossing(C, 2.5, rim, t), Some(true));
        assert_eq!(
            sphere_crossing(C, 2.5, rim - Vec3::X * 1e-12, t),
            Some(true)
        );
        assert_eq!(
            sphere_crossing(C, 2.5, rim + Vec3::X * 1e-7, t),
            Some(false)
        );
        // The rim band scales with the sphere.
        let big = C + Vec3::Y * 2.5e6;
        assert_eq!(
            sphere_crossing(C, 2.5e6, big + Vec3::X * 1e-6, t),
            Some(true)
        );
        assert_eq!(sphere_crossing(C, 0.0, rim, t), None);
        assert_eq!(sphere_crossing(C, 2.5, rim, Vec3::ZERO), None);
        assert_eq!(
            sphere_crossing(C, 2.5, Vec3::new(f64::NAN, 0.0, 0.0), t),
            None
        );
    }

    #[test]
    fn an_offset_past_the_crossing_grows_or_shrinks_the_sphere() {
        assert_eq!(offset_radius(2.5, 0.5, true), Some(3.0));
        assert_eq!(offset_radius(2.5, 0.5, false), Some(2.0));
        assert_eq!(offset_radius(2.5, -0.5, true), Some(2.0));
        assert_eq!(offset_radius(2.5, -0.5, false), Some(3.0));
        assert_eq!(offset_radius(2.5, 2.5, false), None);
        assert_eq!(offset_radius(2.5, -3.0, true), None);
        assert_eq!(offset_radius(2.5, f64::INFINITY, true), None);
    }

    #[test]
    fn an_end_is_the_offset_sphere_or_the_round_side_it_is_within_the_tolerance_of() {
        let tol = pair_tolerance(2e-5, 2e-5);
        assert_eq!(tol, 2e-5);
        let at = |r: f64| End {
            radius: r,
            shift: Vec3::ZERO,
        };
        // No offset is refused for being short: a shell thinner than the tolerance is the offset
        // sphere, either way and on either crossing, as a thicker one is.
        for offset in [1e-9, 1e-7, 1e-5, 1.9e-5, 2e-5, 0.5] {
            assert_eq!(
                end_sphere(2.5, offset, false, tol, &[]),
                Ok(at(2.5 - offset))
            );
            assert_eq!(
                end_sphere(2.5, -offset, true, tol, &[]),
                Ok(at(2.5 - offset))
            );
            assert_eq!(
                end_sphere(2.5, offset, true, tol, &[]),
                Ok(at(2.5 + offset))
            );
        }
        assert_eq!(
            end_sphere(2.5, 2.5, false, tol, &[]),
            Err(EndRefused::NoSize)
        );
        // Within the tolerance of a round side, on either side of it, the side's sphere: its
        // radius about its own axis.
        let shift = Vec3::new(0.0, 1e-5, 0.0);
        let rounds = [
            Round {
                radius: 0.5,
                shift: Vec3::ZERO,
            },
            Round {
                radius: 1.25,
                shift,
            },
        ];
        for r in [1.25 - 1.9e-5, 1.25 - 1e-9, 1.25, 1.25 + 1e-9, 1.25 + 1.9e-5] {
            assert_eq!(
                end_sphere(2.5, 2.5 - r, false, tol, &rounds),
                Ok(End {
                    radius: 1.25,
                    shift
                })
            );
        }
        // Past the tolerance: the offset sphere, about the centre.
        for r in [1.25 - 2.1e-5, 1.25 + 2.1e-5] {
            assert_eq!(
                end_sphere(2.5, 2.5 - r, false, tol, &rounds),
                Ok(at(2.5 - (2.5 - r)))
            );
        }
        assert_eq!(
            end_sphere(2.5, 2.0, false, tol, &rounds),
            Ok(End {
                radius: 0.5,
                shift: Vec3::ZERO
            })
        );
        assert_eq!(
            end_sphere(2.5, f64::NAN, false, tol, &[]),
            Err(EndRefused::Unusable)
        );
        assert_eq!(
            end_sphere(2.5, 0.5, false, 0.0, &[]),
            Err(EndRefused::Unusable)
        );
    }

    #[test]
    fn a_round_side_about_the_travel_through_the_centre_is_coaxial() {
        let (t, tol) = (Vec3::new(-2.0, 0.0, 0.0), 2e-5);
        let on = C + Vec3::X * 7.0;
        let round = |shift: Vec3| {
            Some(Round {
                radius: 1.25,
                shift,
            })
        };
        assert_eq!(
            coaxial_round(C, t, on, Vec3::X, 1.25, 5.0, tol),
            round(Vec3::ZERO)
        );
        // An axis off the centre: the shift reaches from the centre to it, square to the travel.
        let off = Vec3::new(0.0, 1e-5, -1e-6);
        let found = coaxial_round(C, t, on + off, -Vec3::X, 1.25, 5.0, tol);
        assert!(
            found.is_some_and(|r| r.radius == 1.25 && (r.shift - off).length() < 1e-15),
            "{found:?}"
        );
        assert_eq!(
            coaxial_round(C, t, on + Vec3::Y * 0.3, Vec3::X, 1.25, 5.0, tol),
            None
        );
        let tilted = Vec3::new(1.0, 1e-5, 0.0);
        assert_eq!(coaxial_round(C, t, C, tilted, 1.25, 5.0, tol), None);
        assert_eq!(
            coaxial_round(C, t, C, tilted, 1.25, 1.0, tol),
            round(Vec3::ZERO)
        );
        assert_eq!(
            coaxial_round(C, Vec3::ZERO, C, Vec3::X, 1.25, 1.0, tol),
            None
        );
    }

    #[test]
    fn a_line_along_the_travel_meets_the_cup_on_its_crossing() {
        let t = Vec3::new(-2.0, 0.0, 0.0);
        // Through (5, 1.5, 0) about C: the sphere of radius 2.5 is met at x = ±2 from C's x.
        let through = C + Vec3::new(5.0, 1.5, 0.0);
        let out = cup_point(C, 2.5, through, t, true);
        let into = cup_point(C, 2.5, through, t, false);
        assert!(
            out.is_some_and(|q| (q - (C + Vec3::new(-2.0, 1.5, 0.0))).length() < 1e-14),
            "{out:?}"
        );
        assert!(
            into.is_some_and(|q| (q - (C + Vec3::new(2.0, 1.5, 0.0))).length() < 1e-14),
            "{into:?}"
        );
        assert_eq!(cup_point(C, 2.5, C + Vec3::Y * 3.0, t, true), None);
        assert_eq!(cup_point(C, 2.5, C + Vec3::Y * 2.5, t, true), None);
        assert_eq!(cup_point(C, 2.5, through, Vec3::ZERO, true), None);
        assert_eq!(cup_point(C, -1.0, through, t, true), None);
    }

    #[test]
    fn a_point_is_inside_where_the_outward_normal_at_its_foot_points_away() {
        // A ball of radius 2.5 about C: a point 1e-7 inside its pole and one 1e-7 outside.
        let foot = C + Vec3::new(2.5, 0.0, 0.0);
        let out = Vec3::new(1.0, 0.0, 0.0);
        assert_eq!(
            inside_by_foot(foot - out * 1e-7, foot, out, 2.5),
            Some(true)
        );
        assert_eq!(
            inside_by_foot(foot + out * 1e-7, foot, out, 2.5),
            Some(false)
        );
        // On the boundary, a foot on an edge, a normal of no length: undecided.
        assert_eq!(inside_by_foot(foot, foot, out, 2.5), None);
        assert_eq!(
            inside_by_foot(foot + Vec3::new(0.0, 1e-7, 0.0), foot, out, 2.5),
            None
        );
        assert_eq!(
            inside_by_foot(foot - out * 1e-7, foot, Vec3::ZERO, 2.5),
            None
        );
        // Toward the middle of a box off the centre, on the sphere.
        let q = toward_middle(
            C,
            2.0,
            C + Vec3::new(1.0, -1.0, -1.0),
            C + Vec3::new(3.0, 1.0, 1.0),
        );
        assert!(
            q.is_some_and(|q| (q - (C + Vec3::new(2.0, 0.0, 0.0))).length() < 1e-15),
            "{q:?}"
        );
        assert_eq!(
            toward_middle(
                C,
                2.0,
                C - Vec3::new(1.0, 1.0, 1.0),
                C + Vec3::new(1.0, 1.0, 1.0)
            ),
            None
        );
    }

    #[test]
    fn the_foot_lies_on_the_start() {
        let t = Vec3::new(-1.0, 0.0, 0.0);
        let start = Vec3::new(2.5, 0.7, -0.3);
        assert_eq!(foot_on_start(C, t, start), Some(Vec3::new(2.5, C.y, C.z)));
        assert_eq!(foot_on_start(C, Vec3::ZERO, start), None);
    }

    #[test]
    fn points_of_a_sphere_fit_it_and_points_off_one_stray_from_it() {
        // Points on the sphere about C of radius 2.5, by latitude and longitude.
        use crate::math::det::{cos, sin};
        let on =
            |r: f64, a: f64, b: f64| C + Vec3::new(cos(a) * cos(b), sin(a) * cos(b), sin(b)) * r;
        let mut pts = Vec::new();
        for i in 0..12 {
            for j in 0..7 {
                pts.push(on(2.5, f64::from(i) * 0.5, -1.4 + f64::from(j) * 0.45));
            }
        }
        let fit = fit_sphere(&pts);
        assert!(
            fit.is_some_and(|f| (f.center - C).length() < 1e-12
                && (f.radius - 2.5).abs() < 1e-12
                && f.deviation < 1e-12),
            "{fit:?}"
        );
        // One point pushed 3e-5 out: the sphere halves the stray between it and the rest.
        pts[5] = on(2.5 + 3e-5, 2.5, -1.4 + 5.0 * 0.45);
        let fit = fit_sphere(&pts);
        assert!(
            fit.is_some_and(|f| (f.deviation - 1.5e-5).abs() < 2e-6),
            "{fit:?}"
        );
        // A hemisphere's points fit too; a plane's do not.
        let cap: Vec<Point3> = pts.iter().copied().filter(|p| p.z > C.z).collect();
        assert!(fit_sphere(&cap).is_some());
        let flat: Vec<Point3> = (0..20)
            .map(|i| Vec3::new(f64::from(i), f64::from(i * i % 7), 1.0))
            .collect();
        assert_eq!(fit_sphere(&flat), None);
        assert_eq!(fit_sphere(&pts[..3]), None);
    }

    #[test]
    fn the_cup_faces_the_crossing_and_its_skirt_passes_the_box() {
        let (lo, hi) = (Vec3::new(-1.0, -1.0, -1.0), Vec3::new(4.0, 1.0, 1.0));
        let out = facing_cup(C, 2.5, Vec3::new(-3.0, 0.0, 0.0), true, lo, hi).unwrap();
        assert_eq!(out.x, -Vec3::X);
        assert!(out.y.dot(out.x).abs() < 1e-15 && (out.y.length() - 1.0).abs() < 1e-15);
        assert_eq!((out.start, out.sweep), (0.0, HALF_PI));
        let far = (lo - C).length().max((hi - C).length());
        assert!((out.skirt + (2.0 * far + 6.0)).abs() < 1e-12);
        let into = facing_cup(C, 2.5, Vec3::Z, false, lo, hi).unwrap();
        assert_eq!((into.start, into.sweep), (PI, -HALF_PI));
        assert!(into.skirt > 0.0);
        assert!(facing_cup(C, -1.0, Vec3::Z, false, lo, hi).is_none());
        assert!(facing_cup(C, 1.0, Vec3::ZERO, false, lo, hi).is_none());
        assert!(facing_cup(
            C,
            1.0,
            Vec3::Z,
            false,
            lo,
            Vec3::new(f64::INFINITY, 0.0, 0.0)
        )
        .is_none());
    }
    /// A rational quadratic patch of the sphere about C of radius `r`: the quarter arc from the
    /// equator to the pole on xz, turned a quarter about z (each way's middle weight `√½`).
    fn octant(r: f64) -> Vec<Vec<[f64; 4]>> {
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let arc = [(r, 0.0, 1.0), (r, r, h), (0.0, r, 1.0)];
        let turn = [(1.0, 0.0, 1.0), (1.0, 1.0, h), (0.0, 1.0, 1.0)];
        arc.iter()
            .map(|&(rho, z, wa)| {
                turn.iter()
                    .map(|&(cx, cy, wb)| {
                        let w = wa * wb;
                        [(C.x + rho * cx) * w, (C.y + rho * cy) * w, (C.z + z) * w, w]
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn a_spline_on_a_sphere_is_bounded_on_it_and_one_off_it_is_not() {
        let k = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let tol = 2e-5;
        // On it: `G` is 0, its coefficients 0 to rounding; the bound is the rounding's.
        let on = sphere_deviation_bound(&k, &k, &octant(2.5), C, 2.5, tol);
        assert!(on.is_some_and(|b| b < 1e-10), "{on:?}");
        // Against a sphere 1e-6 larger: `|g| = r'² - r²`, the bound then the gap itself.
        let near = sphere_deviation_bound(&k, &k, &octant(2.5), C, 2.5 + 1e-6, tol);
        assert!(near.is_some_and(|b| (b - 1e-6).abs() < 1e-10), "{near:?}");
        // The middle control point pushed 1e-3 along z: the patch's middle moves by
        // `δ = B₁(½)² w₁₁ 1e-3 / w(½,½)` along z (Bernstein `B₁(½) = ½`, the point's weight
        // `w₁₁ = ½`, the middle's `w(½,½) = (½ + ½√½)²`), at 45° to the sphere's normal there:
        // `δ √½` off it to first order, far above the tolerance; the bound is at least that.
        let mut pushed = octant(2.5);
        let h = std::f64::consts::FRAC_1_SQRT_2;
        if let Some(pt) = pushed.get_mut(1).and_then(|r| r.get_mut(1)) {
            pt[2] += 1e-3 * pt[3];
        }
        let w_mid = (0.5 + 0.5 * h) * (0.5 + 0.5 * h);
        let middle = 0.25 * 0.5 * 1e-3 / w_mid * h;
        let off = sphere_deviation_bound(&k, &k, &pushed, C, 2.5, tol);
        assert!(
            off.is_some_and(|b| b >= middle * 0.99 && b > tol),
            "{off:?} against {middle}"
        );
        // No size, and knots that are no B-spline's: no bound.
        assert_eq!(
            sphere_deviation_bound(&k, &k, &octant(2.5), C, -1.0, tol),
            None
        );
        assert_eq!(
            sphere_deviation_bound(&[0.0, 1.0], &k, &octant(2.5), C, 2.5, tol),
            None
        );
    }

    #[test]
    fn a_gap_within_the_tolerance_is_enlarged_clear_of_it() {
        assert_eq!(check_scale(1.0, 2e-5), Some(1.0));
        assert_eq!(check_scale(2e-4, 2e-5), Some(1.0));
        assert!(check_scale(1e-7, 2e-5).is_some_and(|s| (s * 1e-7 - 2e-4).abs() < 1e-18));
        assert_eq!(check_scale(1e-9, 2e-5), None);
        assert_eq!(check_scale(0.0, 2e-5), None);
        assert_eq!(check_scale(f64::NAN, 2e-5), None);
    }

    #[test]
    fn a_boolean_that_changes_the_volume_by_nothing_does_not_agree_with_one_that_must() {
        let ball = 4.0 / 3.0 * PI * 2.5 * 2.5 * 2.5;
        // A cut of 4.4e-8 mm³ from the ball: built, it agrees; not built, it does not.
        assert!(volumes_agree(
            ball,
            ball - 4.4e-8,
            ball - 4.4e-8 * (1.0 + 1e-7)
        ));
        assert!(!volumes_agree(ball, ball, ball - 4.4e-8));
        assert!(!volumes_agree(ball, ball - 8.8e-8, ball - 4.4e-8));
        assert!(volumes_agree(ball, ball, ball));
        assert!(!volumes_agree(ball, f64::NAN, ball));
    }

    #[test]
    fn a_centre_three_tolerances_off_stays_inside_the_coarse_limit() {
        let tau = 2e-5;
        // Real arithmetic: four tolerances are the shell plus a centre shift of three.
        assert_eq!(coarse_deviation_limit(tau), 4.0 * tau);
        assert_eq!(coarse_deviation_limit(tau), tau / approx_tolerance(1.0));
        let r = 2.5;
        let d = 3.0 * tau;
        let centre = Vec3::new(0.0, 0.0, d);
        // Octahedron on the sphere of radius 2.5. Triangle inequality: distances from a
        // centre `d` away lie in `[r - d, r + d]`, so the midrange is at most `d`.
        let pts = [
            Vec3::new(r, 0.0, 0.0),
            Vec3::new(-r, 0.0, 0.0),
            Vec3::new(0.0, r, 0.0),
            Vec3::new(0.0, -r, 0.0),
            Vec3::new(0.0, 0.0, r),
            Vec3::new(0.0, 0.0, -r),
        ];
        let mut lo = f64::INFINITY;
        let mut hi = 0.0_f64;
        for p in pts {
            let dist = (p - centre).length();
            lo = lo.min(dist);
            hi = hi.max(dist);
        }
        let off = 0.5 * (hi - lo);
        // `1e-12` bounds the square root's rounding, not a measured ratio.
        assert!(off <= d + 1e-12, "{off}");
        assert!(!coarse_fit_rejects(centre, &pts, off, tau));
        assert!(!coarse_fit_rejects(
            centre,
            &pts,
            coarse_deviation_limit(tau),
            tau
        ));
        assert!(coarse_fit_rejects(
            centre,
            &pts,
            coarse_deviation_limit(tau) + tau,
            tau
        ));
        // Cap on the same sphere, `0.7² + 2.4² = 2.5²`, so `z ≥ 2.4`. The mean of the unit
        // vectors is longer than a hemisphere's, so a deviation past the limit is not a refusal.
        let cap = [
            Vec3::new(0.0, 0.0, r),
            Vec3::new(0.7, 0.0, 2.4),
            Vec3::new(-0.7, 0.0, 2.4),
            Vec3::new(0.0, 0.7, 2.4),
            Vec3::new(0.0, -0.7, 2.4),
        ];
        assert!(!coarse_fit_rejects(Vec3::ZERO, &cap, 100.0 * tau, tau));
        assert!(!coarse_fit_rejects(centre, &pts, f64::NAN, tau));
        assert!(!coarse_fit_rejects(
            centre,
            &pts,
            coarse_deviation_limit(tau) + tau,
            0.0
        ));
        assert!(!coarse_fit_rejects(
            pts[0],
            &pts,
            coarse_deviation_limit(tau) + tau,
            tau
        ));
    }
}
