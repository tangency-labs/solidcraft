//! How far to revolve a planar profile so it meets a plane. Solidcore decides it
//! ([`solidcore::geom::revolve_plane::sweep_to_plane`]); ops only copies the record's numbers
//! through, the outer loop and not its holes.

use solidcore::geom::revolve_plane::{self, ProfileSeg as KSeg};
use solidcore_record::{Plane, Region2, Seg2, Vec2, Vec3};

const _: () = assert!(solidcore_record::MAX_BEZIER_CTRL == 10);

/// One outer-loop segment in sketch coordinates. [`Bezier`](ProfileSeg::Bezier) `n` is the
/// degree, at most 9, and `p[0..=n]` are its controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ProfileSeg {
    /// Straight segment from `a` to `b`.
    Line {
        /// Start.
        a: [f64; 2],
        /// End.
        b: [f64; 2],
    },
    /// Circular arc about `center`, from angle `start` through `sweep` radians.
    Arc {
        /// Centre.
        center: [f64; 2],
        /// Radius.
        radius: f64,
        /// Start angle, radians.
        start: f64,
        /// Signed sweep, radians.
        sweep: f64,
    },
    /// Cubic Bézier.
    Cubic {
        /// First control, the start.
        p0: [f64; 2],
        /// Second control.
        p1: [f64; 2],
        /// Third control.
        p2: [f64; 2],
        /// Fourth control, the end.
        p3: [f64; 2],
    },
    /// Rational quadratic from `a` to `b` with control `apex` of weight `w`.
    Conic {
        /// Start.
        a: [f64; 2],
        /// Middle control.
        apex: [f64; 2],
        /// End.
        b: [f64; 2],
        /// Weight of `apex`.
        w: f64,
    },
    /// Bézier of degree `n` over `p[0..=n]`.
    Bezier {
        /// Degree.
        n: u8,
        /// Controls; entries past `n` are unused.
        p: [[f64; 2]; 10],
    },
    /// Rational Bézier of degree `n` over `p[0..=n]` with positive weights `w[0..=n]`.
    Rational {
        /// Degree.
        n: u8,
        /// Controls; entries past `n` are unused.
        p: [[f64; 2]; 10],
        /// Their weights; entries past `n` are unused.
        w: [f64; 10],
    },
}

/// Sketch frame: world point `origin + u axis_x + v axis_y`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// Sketch origin.
    pub origin: [f64; 3],
    /// Sketch x.
    pub axis_x: [f64; 3],
    /// Sketch y.
    pub axis_y: [f64; 3],
}

/// Plane the revolve stops on. `normal` is unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StopPlane {
    /// A point on the plane.
    pub origin: [f64; 3],
    /// Unit normal.
    pub normal: [f64; 3],
}

/// A sweep to the extremum of signed distance, and which side of the plane the profile starts on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extremum {
    /// Radians, in `(0, 2π)`.
    pub radians: f64,
    /// The profile starts on the positive side of the plane.
    pub start_positive: bool,
}

/// What to build when neither half-turn through the axis lands its end cap on the plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fallback {
    /// Sweep to this extremum and trim.
    Extremum(Extremum),
    /// The plane is nearer the profile than a revolve can build.
    TooClose,
    /// The profile already lies in the plane.
    ProfileInPlane,
    /// The orbit never meets the plane.
    OutOfReach,
}

/// How to revolve one outer loop onto the target plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SweepToPlane {
    /// The plane contains the axis. `attempts` are `(radians, end cap faces the positive
    /// normal)`. `fallback` is used when neither end cap lands on the plane.
    ThroughAxis {
        /// The two candidate sweeps.
        attempts: [(f64, bool); 2],
        /// Used when neither attempt's end cap is on the plane.
        fallback: Fallback,
    },
    /// Sweep to this extremum of signed distance.
    Extremum(Extremum),
    /// Every point of the profile is on the axis.
    OnAxis,
    /// The profile already lies in the plane.
    ProfileInPlane,
    /// The plane is nearer the profile than a revolve can build.
    TooClose,
    /// The orbit never meets the plane.
    OutOfReach,
    /// The axis direction is zero or not finite.
    Invalid,
}

fn v2(p: Vec2) -> [f64; 2] {
    [p.x, p.y]
}

fn v3(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

fn controls(p: [Vec2; 10]) -> [[f64; 2]; 10] {
    let mut out = [[0.0; 2]; 10];
    for (i, q) in p.into_iter().enumerate() {
        if let Some(slot) = out.get_mut(i) {
            *slot = v2(q);
        }
    }
    out
}

fn seg(s: Seg2) -> ProfileSeg {
    match s {
        Seg2::Line { a, b } => ProfileSeg::Line { a: v2(a), b: v2(b) },
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => ProfileSeg::Arc {
            center: v2(center),
            radius,
            start,
            sweep,
        },
        Seg2::Cubic { p0, p1, p2, p3 } => ProfileSeg::Cubic {
            p0: v2(p0),
            p1: v2(p1),
            p2: v2(p2),
            p3: v2(p3),
        },
        Seg2::Conic { a, apex, b, w } => ProfileSeg::Conic {
            a: v2(a),
            apex: v2(apex),
            b: v2(b),
            w,
        },
        Seg2::Bezier { n, p } => ProfileSeg::Bezier { n, p: controls(p) },
        Seg2::Rational { n, p, w } => ProfileSeg::Rational {
            n,
            p: controls(p),
            w,
        },
    }
}

fn kseg(s: ProfileSeg) -> KSeg {
    match s {
        ProfileSeg::Line { a, b } => KSeg::Line { a, b },
        ProfileSeg::Arc {
            center,
            radius,
            start,
            sweep,
        } => KSeg::Arc {
            center,
            radius,
            start,
            sweep,
        },
        ProfileSeg::Cubic { p0, p1, p2, p3 } => KSeg::Cubic { p0, p1, p2, p3 },
        ProfileSeg::Conic { a, apex, b, w } => KSeg::Conic { a, apex, b, w },
        ProfileSeg::Bezier { n, p } => KSeg::Bezier { n, p },
        ProfileSeg::Rational { n, p, w } => KSeg::Rational { n, p, w },
    }
}

fn map_end(e: revolve_plane::Extremum) -> Extremum {
    Extremum {
        radians: e.radians,
        start_positive: e.start_positive,
    }
}

fn map_fallback(f: revolve_plane::Fallback) -> Fallback {
    match f {
        revolve_plane::Fallback::Extremum(e) => Fallback::Extremum(map_end(e)),
        revolve_plane::Fallback::TooClose => Fallback::TooClose,
        revolve_plane::Fallback::ProfileInPlane => Fallback::ProfileInPlane,
        revolve_plane::Fallback::OutOfReach => Fallback::OutOfReach,
    }
}

fn map_decision(d: revolve_plane::SweepToPlane) -> SweepToPlane {
    match d {
        revolve_plane::SweepToPlane::ThroughAxis { attempts, fallback } => {
            SweepToPlane::ThroughAxis {
                attempts,
                fallback: map_fallback(fallback),
            }
        }
        revolve_plane::SweepToPlane::Extremum(e) => SweepToPlane::Extremum(map_end(e)),
        revolve_plane::SweepToPlane::OnAxis => SweepToPlane::OnAxis,
        revolve_plane::SweepToPlane::ProfileInPlane => SweepToPlane::ProfileInPlane,
        revolve_plane::SweepToPlane::TooClose => SweepToPlane::TooClose,
        revolve_plane::SweepToPlane::OutOfReach => SweepToPlane::OutOfReach,
        revolve_plane::SweepToPlane::Invalid => SweepToPlane::Invalid,
    }
}

/// Where the outer loop of `region`, on `sketch`, revolved about the axis through `axis_origin`
/// along `axis_dir`, first meets the plane through `target_origin` with unit normal
/// `target_normal` (the kernel's [`revolve_plane::sweep_to_plane`]).
#[must_use]
pub fn sweep_to_plane(
    sketch: &Plane,
    axis_origin: Vec2,
    axis_dir: Vec2,
    region: &Region2,
    target_origin: Vec3,
    target_normal: Vec3,
) -> SweepToPlane {
    let segments: Vec<KSeg> = region
        .outer
        .segs
        .iter()
        .copied()
        .map(seg)
        .map(kseg)
        .collect();
    map_decision(revolve_plane::sweep_to_plane(
        revolve_plane::Frame {
            origin: v3(sketch.origin),
            axis_x: v3(sketch.x),
            axis_y: v3(sketch.y),
        },
        v2(axis_origin),
        v2(axis_dir),
        &segments,
        revolve_plane::StopPlane {
            origin: v3(target_origin),
            normal: v3(target_normal),
        },
    ))
}

/// Whether the end cap through `cap_origin` with unit normal `cap_normal` lies on the plane
/// through `plane_origin` with unit normal `plane_normal` and faces its `positive` side, within
/// `tol` (the kernel's [`revolve_plane::sweep_end_cap_faces`]).
#[must_use]
pub fn sweep_end_cap_faces(
    cap_origin: [f64; 3],
    cap_normal: [f64; 3],
    plane_origin: [f64; 3],
    plane_normal: [f64; 3],
    positive: bool,
    tol: f64,
) -> bool {
    revolve_plane::sweep_end_cap_faces(
        cap_origin,
        cap_normal,
        plane_origin,
        plane_normal,
        positive,
        tol,
    )
}
