//! SMLib's sweeps: extrusion (straight or drafted), revolution, sweep along a path, loft through
//! sections or to a point, the screw sweep of a thread or coil, and the sweep of a profile placed
//! at stations (one that twists, scales or follows guide rails along its path). Profiles, paths and
//! sections are lists of [`Curve`]s; each sweep returns a new body.
//!
//! With `cap`, the profile's loops close the ends and the result must be a closed manifold solid
//! ([`Error::NotSolid`] otherwise); without, it is the swept sheet.

use serde_json::json;

use crate::trace;
use crate::{Brep, Result, core};

/// Screw-sweep topology and its approximation tolerance.
#[derive(Clone, Copy, Debug)]
pub struct ScrewSweepOptions<'a> {
    /// Optional radial law as `(turn, offset)` pairs.
    pub law: Option<&'a [(f64, f64)]>,
    /// Join spline walls across cylinder seams; false retains the historical faces.
    pub join_spline_walls: bool,
    /// Maximum wall approximation error, mm.
    pub tolerance: f64,
}

/// A 3D curve of a profile, path or section.
pub use solidcore_ops::sweep::Curve;

/// How a drafted [`Brep::extrude`] closes the gap its offset opens at a sharp corner of the
/// profile. Where the offsets overlap instead, all three trim them where they cross.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DraftCorner {
    /// Each wall continues as itself (a line's plane, an arc's cone) until it meets its
    /// neighbour: every section is the profile's curves offset and continued as themselves.
    #[default]
    Curvature,
    /// Each offset curve continues straight along its end tangent: a flat face each side.
    Tangent,
    /// An arc about the corner: a cone about it.
    Round,
}

/// Why [`DraftCorner::Curvature`] could not close a corner ([`Error::Corner`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CornerRefusal {
    /// The continued curves do not meet (two parallel lines, two circles that part).
    Apart,
    /// A wall closes before or at the far end: its neighbours meet across it, or its arc shrinks to its
    /// centre.
    WallCloses,
    /// A curve there is neither a line nor an arc: its wall has no exact continuation.
    NotExact,
}

/// Where a drafted wall closes before the far end ([`Error::Corner`]), and what builds instead.
/// Lengths are along the extrusion, from its start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallClosing {
    /// How far from the start it closes (mm).
    pub depth: f64,
    /// What closes there.
    pub part: ClosingPart,
    /// The size of that part of the profile.
    pub size: Option<f64>,
    /// A distance just short of the closing that was built with the same draft (mm).
    pub distance: Option<f64>,
    /// A draft just short of the closing that was built over the same distance (degrees from
    /// straight, either way).
    pub draft: Option<f64>,
}

/// The part of a drafted profile that closes ([`WallClosing`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClosingPart {
    /// A strip between two parallel lines: its size is its width.
    Strip,
    /// An arc: its size is its radius.
    Arc,
    /// Walls that meet otherwise, of no one size.
    Other,
}

impl WallClosing {
    /// The same closing measured from `by` mm further back along the extrusion's axis (`by` < 0:
    /// from inside it), for a caller whose profile is not the section at the start: the wall
    /// leans by `draft` radians through it. A closing at or behind the profile has no size there,
    /// and no other draft is known to build, since each gives the start another section.
    pub fn from_profile(self, by: f64, draft: f64) -> Option<Self> {
        if by == 0.0 {
            return Some(self);
        }
        let depth = self.depth + by;
        (depth > 0.0).then(|| WallClosing {
            depth,
            part: self.part,
            size: self.size.map(|_| closing_size(self.part, depth, draft)).filter(|_| self.part != ClosingPart::Other),
            distance: self.distance.map(|d| d + by).filter(|d| *d > 0.0),
            draft: None,
        })
    }
}

/// The size of the profile's `part` that a wall leaning `draft` radians closes `depth` mm on.
pub(crate) fn closing_size(part: ClosingPart, depth: f64, draft: f64) -> f64 {
    let offset = cad_geom::extrude::draft_offset(depth, draft);
    if part == ClosingPart::Strip { 2.0 * offset } else { offset }
}

/// The clauses that follow "the draft closes the wall at a corner before the far end".
impl std::fmt::Display for WallClosing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let depth = short(self.depth);
        match (self.part, self.size) {
            (ClosingPart::Strip, Some(w)) => write!(f, ": the profile is {} mm wide there, which closes {depth} mm from the start", short(w))?,
            (ClosingPart::Arc, Some(r)) => write!(f, ": the arc there has a radius of {} mm, which closes {depth} mm from the start", short(r))?,
            _ => write!(f, ": it closes {depth} mm from the start")?,
        }
        match (self.distance.map(short), self.draft.map(short)) {
            (Some(d), Some(a)) => write!(f, "; a distance of {d} mm builds, and so does a taper within {a}° of straight"),
            (Some(d), None) => write!(f, "; a distance of {d} mm builds"),
            (None, Some(a)) => write!(f, "; a taper within {a}° of straight builds"),
            (None, None) => Ok(()),
        }
    }
}

/// `x` to at most four decimals, without trailing zeros.
fn short(x: f64) -> String {
    let s = format!("{x:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// How the profile is carried along a [`Brep::sweep`] path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SweepFrame {
    /// It turns with the path, keeping its attitude to the path's tangent.
    Follow,
    /// It only moves along the path, keeping its orientation.
    Translate,
}

/// How the ends of a [`Brep::sweep_stations`] close.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ends {
    /// Left open: the swept sheet.
    Open,
    /// Capped by the first and last sections: a closed solid.
    Capped,
    /// Joined: the last section lies on the first (a sweep round a closed path), the walls' ends
    /// glued to their starts into a closed solid.
    Joined,
}

/// An affine map of a [`Brep::sweep_stations`] station: a point `x` goes to `m · x + t`, `m`
/// given by its columns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub m: [[f64; 3]; 3],
    pub t: [f64; 3],
}

/// Most stations of one [`Brep::sweep_stations`].
pub const MAX_STATIONS: usize = 4096;
/// Most profile curves times stations of one [`Brep::sweep_stations`].
pub const MAX_STATION_CURVES: usize = 400_000;

/// Most curves one list may hold.
pub const MAX_CURVES: usize = 16_384;
/// Highest degree of a [`Curve::Nurbs`].
pub(crate) const CURVE_MAX_DEGREE: usize = 25;
/// Most control points of a [`Curve::Nurbs`].
pub(crate) const CURVE_MAX_POINTS: usize = 100_000;

/// What [`Brep::drop_path`] makes of a path.
#[derive(Clone, Debug, PartialEq)]
pub enum DroppedPath {
    /// The path's feet on the face's surface. A trim of the face can still cut them.
    Whole(Vec<(Curve, [f64; 2])>),
    /// Some of the path's feet lie on the face and others do not.
    RunsOff,
    /// The feet lie on the face, but SMLib gives no curve through some of them.
    Incomplete,
}

impl Brep {
    /// A sheet of planar faces bounded by `loops`: closed loops of curves in one plane, in any
    /// order, nested as outer loops, their holes and islands in the holes.
    pub fn planar_faces(loops: &[Curve]) -> Result<Brep> {
        let r = core::sweep::planar_faces(loops).map(Brep::made_core);
        trace::made("planar_faces", &[], &r, || json!({"loops": trace::curves(loops)}));
        r
    }

    /// The planar `profile` extruded `distance` along the unit `direction` (square to its plane).
    /// `draft` (radians) leans the walls: positive inward, negative outward; a drafted profile is
    /// one closed loop, its curves in order, and `direction` is its normal (either way round).
    /// `corner` closes a drafted profile's sharp corners; a corner it cannot close is
    /// [`Error::Corner`] (with [`CornerRefusal::NotExact`] where, under
    /// [`DraftCorner::Curvature`], a curve of a profile with a sharp corner is neither a line nor
    /// an arc).
    pub fn extrude(profile: &[Curve], direction: [f64; 3], distance: f64, draft: f64, corner: DraftCorner, cap: bool) -> Result<Brep> {
        let r = core::sweep::extrude(profile, direction, distance, draft, corner, cap).map(Brep::made_core);
        trace::made("extrude", &[], &r, || {
            let corner = match corner {
                DraftCorner::Curvature => "curvature",
                DraftCorner::Tangent => "tangent",
                DraftCorner::Round => "round",
            };
            json!({"profile": trace::curves(profile), "direction": direction, "distance": distance, "draft": draft, "corner": corner, "cap": cap})
        });
        r
    }

    /// The planar `profile` turned `angle` radians (0 < angle <= 2 pi) right-handed about the
    /// axis through `origin` along `direction`, in the profile's plane (touching it at most).
    pub fn revolve(profile: &[Curve], origin: [f64; 3], direction: [f64; 3], angle: f64, cap: bool) -> Result<Brep> {
        Self::revolve_profile(profile, origin, direction, angle, cap, false)
    }

    /// Like [`Self::revolve`], with contiguous pieces of the same circle certified and joined
    /// before turning the profile.
    pub fn revolve_joining_arcs(profile: &[Curve], origin: [f64; 3], direction: [f64; 3], angle: f64, cap: bool) -> Result<Brep> {
        Self::revolve_profile(profile, origin, direction, angle, cap, true)
    }

    fn revolve_profile(profile: &[Curve], origin: [f64; 3], direction: [f64; 3], angle: f64, cap: bool, join_arcs: bool) -> Result<Brep> {
        let revolve = |curves: &[Curve]| core::sweep::revolve(curves, origin, direction, angle, cap);
        let (result, joined) = if join_arcs {
            let join = || solidcore_ops::sweep::join_profile_arcs(profile);
            let joined = match crate::stop::token() {
                Some(stop) => solidcore_ops::cancel::within(&stop, join),
                None => join(),
            };
            match joined {
                Ok(curves) => (revolve(&curves), Some(curves)),
                Err(e) => (
                    Err(match e {
                        solidcore_ops::Error::Argument => crate::Error::Argument,
                        solidcore_ops::Error::Cancelled => crate::Error::Cancelled("smlib_revolve"),
                        e => crate::Error::Refused(e),
                    }),
                    None,
                ),
            }
        } else {
            (revolve(profile), None)
        };
        let r = result.map(Brep::made_core);
        // Replay the profile actually sent to the sweep, without needing the join recipe.
        trace::made(
            "revolve",
            &[],
            &r,
            || json!({"profile": trace::curves(joined.as_deref().unwrap_or(profile)), "origin": origin, "direction": direction, "angle": angle, "cap": cap}),
        );
        r
    }

    /// `profile` swept along `path` (end-to-end curves), carried with the path's start: the
    /// profile keeps its place relative to it. The walls are B-spline approximations, one per
    /// stretch of profile between tangent breaks.
    pub fn sweep(profile: &[Curve], path: &[Curve], frame: SweepFrame, cap: bool) -> Result<Brep> {
        let r = core::sweep::sweep_placed(profile, path, frame, cap).map(|(b, _)| Brep::made_core(b));
        trace::made(
            "sweep",
            &[],
            &r,
            || json!({"profile": trace::curves(profile), "path": trace::curves(path), "frame": frame_word(frame), "cap": cap}),
        );
        r
    }

    /// [`Brep::sweep`], with where the sweep placed the profile: the rigid motions carrying the
    /// profile as given onto its first section, a section about half way along and its last
    /// section. Only the sweep knows them (the curve sweep turns the profile on a frame it works
    /// out from point to point along the path); a sweep that carries on from where this one left
    /// the profile starts from the last.
    pub fn sweep_placed(profile: &[Curve], path: &[Curve], frame: SweepFrame, cap: bool) -> Result<(Brep, [Affine; 3])> {
        let r = core::sweep::sweep_placed(profile, path, frame, cap).map(|(b, m)| (Brep::made_core(b), m));
        trace::call(
            "sweep",
            &[],
            &r,
            |(b, _)| vec![b.id],
            || json!({"profile": trace::curves(profile), "path": trace::curves(path), "frame": frame_word(frame), "cap": cap}),
        );
        r
    }

    /// The `curves` projected along `direction` (pointing from them toward the face) onto the
    /// face nearest `face_point` (within `pick_tolerance`; [`Error::NoMatch`] or
    /// [`Error::Ambiguous`] otherwise): SMLib's parallel projection onto the face's surface,
    /// trimmed to the face, each curve within `tolerance` of the true projection, as the NURBS
    /// SMLib made with its interval. No projection at all is [`Error::Empty`].
    pub fn project_curves(
        &self,
        face_point: [f64; 3],
        pick_tolerance: f64,
        curves: &[Curve],
        direction: [f64; 3],
        tolerance: f64,
    ) -> Result<Vec<(Curve, [f64; 2])>> {
        core::sweep::project_curves(self.core(), face_point, pick_tolerance, curves, direction, tolerance)
    }

    /// The path `curves` dropped onto the face nearest `face_point` (within `pick_tolerance`;
    /// [`Error::NoMatch`] or [`Error::Ambiguous`] otherwise) square to its surface: each point of
    /// a curve goes to its foot on the surface, over the face's parameter box, each curve within
    /// `tolerance`, as the NURBS SMLib made with its interval. A path only partly on the face, or
    /// one SMLib drops only in part, is said to be so. None landing is [`Error::Empty`].
    pub fn drop_path(&self, face_point: [f64; 3], pick_tolerance: f64, curves: &[Curve], tolerance: f64) -> Result<DroppedPath> {
        core::sweep::drop_path(self.core(), face_point, pick_tolerance, curves, tolerance)
    }

    /// [`Brep::project_curves`], each curve with the parameters inside its interval, in order,
    /// where it turns back at the outline of the face's surface seen along `direction`: between
    /// two of them it lies on the near side of the face or on the far one.
    #[allow(clippy::type_complexity)]
    pub fn project_curves_with_turns(
        &self,
        face_point: [f64; 3],
        pick_tolerance: f64,
        curves: &[Curve],
        direction: [f64; 3],
        tolerance: f64,
    ) -> Result<Vec<(Curve, [f64; 2], Vec<f64>)>> {
        core::sweep::project_curves_with_turns(self.core(), face_point, pick_tolerance, curves, direction, tolerance)
    }

    /// [`Brep::project_curves`] with each piece on the face continued past the face's edges on
    /// the face's surface extended, untrimmed, until the curve ends or the projection turns
    /// round the surface's outline: per piece, the face's curves, their continuation (`None`
    /// where it cannot be made) and whether the continuation stops short of the curve's end at
    /// the extension's limit. None on the face is [`Error::Empty`].
    #[allow(clippy::type_complexity)]
    pub fn project_curves_past_face(
        &self,
        face_point: [f64; 3],
        pick_tolerance: f64,
        curves: &[Curve],
        direction: [f64; 3],
        tolerance: f64,
    ) -> Result<Vec<(Vec<(Curve, [f64; 2])>, Option<(Curve, [f64; 2])>, bool)>> {
        core::sweep::project_curves_past_face(self.core(), face_point, pick_tolerance, curves, direction, tolerance)
    }

    /// The section of the face nearest `face_point` by the plane through `plane_point` square to
    /// `plane_normal`, as the NURBS SMLib made with their intervals. None is [`Error::Empty`].
    pub fn face_section(
        &self,
        face_point: [f64; 3],
        pick_tolerance: f64,
        plane_point: [f64; 3],
        plane_normal: [f64; 3],
        tolerance: f64,
    ) -> Result<Vec<(Curve, [f64; 2])>> {
        core::sweep::face_section(self.core(), face_point, pick_tolerance, plane_point, plane_normal, tolerance)
    }

    /// A loft (skin) through `sections` (at least two closed loops), `degree` (1 ruled, 2 or 3)
    /// across them.
    pub fn loft(sections: &[Vec<Curve>], degree: u32, cap: bool) -> Result<Brep> {
        Self::loft_with(sections, degree, cap, solidcore_ops::sweep::LoftOptions::default())
    }

    /// [`Brep::loft`] with solidcore's `options`.
    pub fn loft_with(sections: &[Vec<Curve>], degree: u32, cap: bool, options: solidcore_ops::sweep::LoftOptions) -> Result<Brep> {
        let r = core::sweep::loft(sections, degree, cap, options).map(Brep::made_core);
        trace::made("loft", &[], &r, || {
            let sections = sections.iter().map(|s| trace::curves(s)).collect::<Vec<_>>();
            let mut call = json!({"sections": sections, "degree": degree, "cap": cap, "homogeneous_spacing": options.homogeneous_spacing});
            if !options.align_circle_seams {
                call["align_circle_seams"] = json!(false);
            }
            if options.turns_matched {
                call["turns_matched"] = json!(true);
            }
            call
        });
        r
    }

    /// The planar `profile` placed by each of `stations` in turn (2…[`MAX_STATIONS`], each
    /// section exactly the profile's image), its walls skinned through the sections, cubic
    /// across them: one wall per profile curve. `ends` says how the ends close.
    pub fn sweep_stations(profile: &[Curve], stations: &[Affine], ends: Ends) -> Result<Brep> {
        let r = core::sweep::sweep_stations(profile, stations, ends).map(Brep::made_core);
        trace::made("sweep_stations", &[], &r, || {
            let ends = match ends {
                Ends::Open => "open",
                Ends::Capped => "capped",
                Ends::Joined => "joined",
            };
            json!({"profile": trace::curves(profile), "stations": stations.iter().map(trace::affine).collect::<Vec<_>>(), "ends": ends})
        });
        r
    }

    /// A loft from the planar `section` (one closed loop of lines, in order) to the point `apex`
    /// off its plane: a pyramid, its base the section and a triangle on each line.
    pub fn loft_to_point(section: &[Curve], apex: [f64; 3]) -> Result<Brep> {
        let r = core::sweep::loft_to_point(section, apex).map(Brep::made_core);
        trace::made("loft_to_point", &[], &r, || json!({"section": trace::curves(section), "apex": apex}));
        r
    }

    /// A loft from the planar `section` (one closed loop of curves, in order) to the point `apex`
    /// off its plane with a tangent tip: a dome, its base the section and one curved wall on each
    /// curve, reaching the apex tangent to the plane through it parallel to the section's.
    pub fn loft_to_point_tangent(section: &[Curve], apex: [f64; 3]) -> Result<Brep> {
        let r = core::sweep::loft_to_point_tangent(section, apex).map(Brep::made_core);
        trace::made("loft_to_point_tangent", &[], &r, || json!({"section": trace::curves(section), "apex": apex}));
        r
    }

    /// A loft from the planar first of `sections` through the rest (stations, each a NURBS curve
    /// per curve of the first, a column's curves of one degree and knots) to the point `apex` off
    /// the first's plane: the base the first section, and on each of its curves one wall skinned
    /// through its column to the apex, at `params` (where each section lies along the loft, then
    /// the apex: increasing from 0 to 1). A loft to a point following guide rails.
    pub fn loft_to_point_through(sections: &[Vec<Curve>], apex: [f64; 3], params: &[f64]) -> Result<Brep> {
        let r = core::sweep::loft_to_point_through(sections, apex, params).map(Brep::made_core);
        trace::made(
            "loft_to_point_through",
            &[],
            &r,
            || json!({"sections": sections.iter().map(|s| trace::curves(s)).collect::<Vec<_>>(), "apex": apex, "params": params}),
        );
        r
    }

    /// `profile` carried by a screw motion about the axis through `origin` along `direction`:
    /// `turns` right-handed turns about it, rising `pitch` (signed) per turn, capped at both ends,
    /// its walls within about `tolerance` of the true screw surfaces.
    pub fn screw_sweep(profile: &[Curve], origin: [f64; 3], direction: [f64; 3], pitch: f64, turns: f64, tolerance: f64) -> Result<Brep> {
        Self::screw_sweep_faces(profile, origin, direction, pitch, turns, tolerance).map(|(brep, _)| brep)
    }

    /// [`screw_sweep`](Self::screw_sweep) with the profile curve each face of the result comes
    /// from: entry `i` is the index into `profile` of the curve that face `i` is a wall of, and
    /// `None` for a cap.
    pub fn screw_sweep_faces(
        profile: &[Curve],
        origin: [f64; 3],
        direction: [f64; 3],
        pitch: f64,
        turns: f64,
        tolerance: f64,
    ) -> Result<(Brep, Vec<Option<usize>>)> {
        let r = core::sweep::screw_sweep_faces(profile, origin, direction, pitch, turns, None, tolerance, false)
            .map(|(body, faces)| (Brep::made_core(body), faces));
        trace::call(
            "screw_sweep",
            &[],
            &r,
            |(brep, _)| vec![brep.id],
            || json!({"profile": trace::curves(profile), "origin": origin, "direction": direction, "pitch": pitch, "turns": turns, "tolerance": tolerance}),
        );
        r
    }

    /// [`screw_sweep_faces`](Self::screw_sweep_faces) with a pitch that changes along the turns:
    /// linear between the `(turn, pitch)` pairs of `pitches` (turns strictly ascending within
    /// [0, `turns`], pitches of one sign), held before the first and after the last. A spring with
    /// closed end turns. Neighbouring turns may not meet.
    pub fn screw_sweep_pitches(
        profile: &[Curve],
        origin: [f64; 3],
        direction: [f64; 3],
        turns: f64,
        pitches: &[(f64, f64)],
        tolerance: f64,
    ) -> Result<(Brep, Vec<Option<usize>>)> {
        let r = core::sweep::screw_sweep_pitches(profile, origin, direction, turns, pitches, tolerance)
            .map(|(body, faces)| (Brep::made_core(body), faces));
        trace::call(
            "screw_sweep_pitches",
            &[],
            &r,
            |(brep, _)| vec![brep.id],
            || json!({"profile": trace::curves(profile), "origin": origin, "direction": direction, "turns": turns, "pitches": pitches, "tolerance": tolerance}),
        );
        r
    }

    /// Whether `profile` lies in one half-plane through the axis (through `origin` along
    /// `direction`): the test [`screw_sweep`](Self::screw_sweep) makes of its section, so a caller
    /// judging a section judges it as the sweep does.
    pub fn screw_section_holds_axis(profile: &[Curve], origin: [f64; 3], direction: [f64; 3]) -> Result<bool> {
        core::sweep::screw_section_holds_axis(profile, origin, direction)
    }

    /// [`screw_sweep`](Self::screw_sweep) with the profile moved off the axis as it turns: at turn
    /// t every point of it first moves `offset(t)` mm away from the axis (negative: towards it)
    /// in its half-plane, `offset` piecewise linear through the `(turn, offset)` pairs of `law`
    /// (turns strictly ascending within [0, `turns`], held before the first and after the last).
    /// A thread's groove fading in or out over a runout, or a taper. The profile must lie in a
    /// half-plane bounded by the axis.
    pub fn screw_sweep_radial(
        profile: &[Curve],
        origin: [f64; 3],
        direction: [f64; 3],
        pitch: f64,
        turns: f64,
        law: &[(f64, f64)],
        tolerance: f64,
    ) -> Result<Brep> {
        let r = core::sweep::screw_sweep(profile, origin, direction, pitch, turns, Some(law), tolerance, false).map(Brep::made_core);
        trace::made("screw_sweep", &[], &r, || {
            json!({"profile": trace::curves(profile), "origin": origin, "direction": direction, "pitch": pitch, "turns": turns,
                "law": law, "tolerance": tolerance})
        });
        r
    }

    /// A screw sweep with explicit face layout. The historical entry points retain
    /// half-turn faces; new thread features request continuous spline walls here.
    pub fn screw_sweep_with_options(
        profile: &[Curve],
        origin: [f64; 3],
        direction: [f64; 3],
        pitch: f64,
        turns: f64,
        options: ScrewSweepOptions<'_>,
    ) -> Result<Brep> {
        let r = core::sweep::screw_sweep(profile, origin, direction, pitch, turns, options.law, options.tolerance, options.join_spline_walls)
            .map(Brep::made_core);
        trace::made("screw_sweep", &[], &r, || {
            json!({
                "profile": trace::curves(profile), "origin": origin, "direction": direction,
                "pitch": pitch, "turns": turns, "law": options.law,
                "tolerance": options.tolerance, "join_spline_walls": options.join_spline_walls,
            })
        });
        r
    }
}

/// A sweep frame's name in a trace.
fn frame_word(f: SweepFrame) -> &'static str {
    match f {
        SweepFrame::Follow => "follow",
        SweepFrame::Translate => "translate",
    }
}

#[cfg(test)]
#[path = "sweeps_tests.rs"]
mod tests;
