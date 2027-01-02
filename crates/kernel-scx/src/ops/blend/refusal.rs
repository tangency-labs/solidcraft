//! What is said of a blend scx refuses: too large, with a size that builds where scx names one, or the
//! reason in the user's words. The rest is sorted as for any operation ([`sorted`]).

use scx_blend::{GeomError, InsertError, KeepError, PlanError, RimConeError, RollWhy, TraceError};
use scx_brep::op::{ChamferSize, NotHonoured, Warning, WarningKind};
use scx_brep::{EdgeId, Entity, Located as _, Locus};
use scx_num::error::ErrorKind;
use scx_num::units::Length;
use scx_num::vector3d::Point3;
use solidcraft_kernel_api::fit::{built_fit_note, trimmed_mm};
use solidcraft_kernel_api::{BackendError, Place, PlaceOn, Vec3};

use super::{CHAMFER, warned};
use crate::body::ScxBody;
use crate::refusal::sorted;

// Solidcore's reasons for a blend with no room, word for word: the app reads them.
const KEEPS_NO_EDGE: &str = "the round or chamfer runs past its faces and keeps none of its edge";
const CUTS_THE_PART: &str = "the blend would cut the part in pieces";
const BREAKS_THROUGH: &str = "the blend would break through a wall into the hollow behind it";
const INTO_MATERIAL: &str = "the blend runs off a face into the material";
const AS_WIDE_AS_A_FACE: &str = "is as wide as a face";

/// scx's refusal `e` of a blend (`what`: "fillet", "chamfer") of `body`, with the places it names.
/// `several_sizes`: a chamfer of two distances or an angle, where the size scx names is the larger
/// side's, and no one size to try.
pub(super) fn of(what: &str, several_sizes: bool, body: &ScxBody, e: &InsertError) -> BackendError {
    let error = match e.kind() {
        // A stop and a spent budget say nothing of the size or the shape.
        kind @ (ErrorKind::Cancelled | ErrorKind::Exhausted) => sorted(what, kind, e),
        kind => match too_large(what, several_sizes, body, e) {
            Some(error) => error,
            None => match reason(what, e) {
                Some(why) => BackendError::Invalid(why),
                None => sorted(what, kind, plain(e)),
            },
        },
    };
    located(error, places(body, e))
}

/// A chamfer that scx built at another size than asked, because none of the asked size fits the curved
/// faces at an edge: it can be far too large, so it is refused.
pub(super) fn at_another_size(body: &ScxBody, warnings: &[Warning]) -> Option<BackendError> {
    let (edge, asked, built) = warnings.iter().find_map(|w| match (w.kind, w.entity) {
        (WarningKind::PickNotHonoured { why: NotHonoured::ChamferOnStraightSection { asked, built, .. } }, entity) => {
            Some((if let Entity::Edge(e) = entity { Some(e) } else { None }, asked, built))
        }
        _ => None,
    })?;
    let at = edge.map_or_else(String::new, |e| at_edge(body, e));
    let why =
        format!("the chamfer is larger than the faces beside its edges allow{at}: it would come out at {} instead of {}", sizes(built), sizes(asked));
    Some(located(BackendError::TooLarge { why, largest: None }, edge.map(|e| warned::edge(body, e)).into_iter().collect()))
}

/// `e` as a blend too large for the faces around it, where it is one.
fn too_large(what: &str, several_sizes: bool, body: &ScxBody, e: &InsertError) -> Option<BackendError> {
    let shown = no_room(what, e).unwrap_or_else(|| plain(e));
    // The size to try, and its words.
    let named = |fits: f64| (fits > 0.0 && !several_sizes).then(|| (fits, format!("; {}", built_fit_note(size_word(what), rounded_down(fits)))));
    let (why, fit) = match e {
        InsertError::TooLarge { edge, fits, .. } => (at_edge(body, *edge), named(*fits)),
        InsertError::BreaksThrough(through) => {
            (format!(", at {}: {shown}", coordinates(through.at())), through.fit().map(Length::mm).and_then(named))
        }
        InsertError::BandsCross { .. } => (format!(": the blends of two edges overlap on a face they share ({shown})"), None),
        InsertError::Plan(
            PlanError::Trace {
                cause:
                    TraceError::TooTight { fits, .. }
                    | TraceError::OffsetCollapses { fits, .. }
                    | TraceError::RollsPastEnd { fits: Some(fits), .. }
                    | TraceError::BallFolds { fits: Some(fits), .. },
                ..
            }
            | PlanError::IntoThePart { fits, .. },
        ) if *fits > 0.0 => (format!(" ({shown})"), named(*fits)),
        InsertError::Plan(PlanError::Trace {
            cause: TraceError::TooTight { .. } | TraceError::OffsetCollapses { .. } | TraceError::RollsPastEnd { .. },
            ..
        }) => (format!(" ({shown})"), None),
        InsertError::Geom { cause: GeomError::PassesOverEndFace { fits, .. }, .. } if *fits > 0.0 => {
            (format!(": it passes over the face it ends on ({shown})"), named(*fits))
        }
        // Below this size it ends there, which doesn't say that it builds at it.
        InsertError::Geom { cause: GeomError::PastSideEdge { fits, .. } | GeomError::OverflowsSideEdge { fits, .. }, .. } if *fits > 0.0 => {
            let below = format!("only a {} below {} mm can end there", size_word(what), trimmed_mm(*fits));
            (format!(": it runs past the side edge of the face it ends on ({shown}); {below}"), None)
        }
        InsertError::Kept { cause: KeepError::SupportTaken { .. }, .. } | InsertError::WholeRim { cause: KeepError::SupportTaken { .. }, .. } => (
            format!(
                ": it would take away all the material under the boss that stands beside the edge. Use a smaller {}, or add the boss after the {what}",
                size_word(what)
            ),
            None,
        ),
        _ => return None,
    };
    let (largest, note) = fit.unzip();
    let why = format!("the {what} is larger than the faces beside its edges allow{why}{}", note.unwrap_or_default());
    Some(BackendError::TooLarge { why, largest })
}

/// Why the shape refuses the blend, in the user's words, where there is something to do about it or a
/// reason the app reads.
fn reason(what: &str, e: &InsertError) -> Option<String> {
    let word = size_word(what);
    Some(match e {
        InsertError::TooSmall { .. } => format!("the {what} is too small to change the part ({})", plain(e)),
        InsertError::EdgeUsedUp { .. } => {
            format!(
                "larger blends beside one of the {what}'s edges take that edge whole: leave it out, or use a smaller {word} on the edges beside it"
            )
        }
        InsertError::TouchLine { at, .. } => format!(
            "the {what} can't end at {}: two rounds touch along a line there and leave no wall between them to end on. Make those rounds a little smaller",
            coordinates(*at)
        ),
        InsertError::RimPinch { at, .. } => {
            format!("the {what} is too large at {}: {CUTS_THE_PART}. Use a smaller {word}", coordinates(*at))
        }
        InsertError::CrossingPasses { .. } => {
            format!("the {what} covers another picked edge whole, and the two could not be joined there: pick fewer edges, or use a smaller {word}")
        }
        InsertError::Kept { cause: KeepError::StandsInCut { .. }, .. } => {
            format!("the {what} reaches a part that stands out of a cut beside the edge: use a smaller {word}, or make the {what} before that part")
        }
        InsertError::Unrolled { why: RollWhy::Outgrown { most, .. }, .. } => format!(
            "the {what} is too large for the face it would run on to past a smooth edge: no {word} above {} mm touches both sides there",
            trimmed_mm(*most)
        ),
        InsertError::Unrolled { why: RollWhy::FarEdge { .. }, .. } => format!(
            "the {what} is wider than a face beside its edge, and can't keep that face's far edge where it also stops at the edge's end: let it go past the far edge, or use a smaller {word}"
        ),
        InsertError::Unrolled { why: RollWhy::Interacts { .. }, .. } => format!(
            "the {what} of an edge runs past a face that another picked edge's {what} changes too: leave this edge out, or use a smaller {word}"
        ),
        _ if matches!(trace_cause(e), Some(TraceError::NotTwoFaces { .. })) => {
            format!("the {what} needs an edge between two faces. An open rim has one: pick another edge, or thicken the surface first")
        }
        _ => format!("the {what} can't be built on the faces beside its edge: {}", no_room(what, e)?),
    })
}

/// Solidcore's reason for `e`, where it is a blend with no room.
fn no_room(what: &str, e: &InsertError) -> Option<String> {
    Some(match e {
        InsertError::BreaksThrough(_) => BREAKS_THROUGH.into(),
        InsertError::RimPinch { .. } => CUTS_THE_PART.into(),
        InsertError::IntoMaterial { .. } => INTO_MATERIAL.into(),
        InsertError::RimCone { cause: RimConeError::RunsIntoMaterial { at }, .. } => format!("{INTO_MATERIAL}, at {}", coordinates(*at)),
        InsertError::Unrolled { why: RollWhy::KeepsNothing { .. }, .. } => KEEPS_NO_EDGE.into(),
        _ => match trace_cause(e)? {
            TraceError::OffsetCollapses { .. } if what == CHAMFER => {
                format!("the offset {AS_WIDE_AS_A_FACE} it runs along, so the chamfer cannot end at the edge's end")
            }
            TraceError::OffsetCollapses { .. } => {
                format!("the ball {AS_WIDE_AS_A_FACE} it rolls on, so its centre stays put and the round cannot end at the edge's end")
            }
            TraceError::StandsStill { .. } => format!("the ball {AS_WIDE_AS_A_FACE} it rolls on, so its centre stays put"),
            _ => return None,
        },
    })
}

fn trace_cause(e: &InsertError) -> Option<&TraceError> {
    match e {
        InsertError::Plan(PlanError::Trace { cause, .. } | PlanError::Read { cause, .. }) => Some(cause),
        InsertError::EndFaces { cause, .. } => trace_cause(cause),
        _ => None,
    }
}

fn size_word(what: &str) -> &'static str {
    if what == CHAMFER { "distance" } else { "radius" }
}

/// A size as it is shown, to six places, never above itself: the app reads it back and asks for it.
fn rounded_down(size: f64) -> f64 {
    let down = (size * 1e6 * (1.0 + 1e-12)).floor() / 1e6;
    if down > 0.0 { down } else { size }
}

fn sizes(of: ChamferSize) -> String {
    match of {
        ChamferSize::Distances { first, second } => format!("{} mm × {} mm", trimmed_mm(first.mm()), trimmed_mm(second.mm())),
        ChamferSize::DistanceAngle { distance, angle } => format!("{} mm, {}°", trimmed_mm(distance.mm()), trimmed_mm(angle.rad().to_degrees())),
        _ => "another size".into(),
    }
}

/// scx's words for `e`, without the rows of scx's own plan (" (row BL16)"), which no user knows.
fn plain(e: &InsertError) -> String {
    const ROW: &str = " (row ";
    let said = e.to_string();
    let mut parts = said.split(ROW);
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        match part.split_once(')') {
            Some((code, after)) if code.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')) => out.push_str(after),
            _ => {
                out.push_str(ROW);
                out.push_str(part);
            }
        }
    }
    out
}

// ---- places

fn at_edge(body: &ScxBody, e: EdgeId) -> String {
    scx_bodyq::edge_middle(body.brep(), e).map_or_else(String::new, |p| format!(", at the edge at {}", coordinates(p)))
}

/// `p` in words. A coordinate that shows as zero is shown without a sign.
fn coordinates(p: Point3) -> String {
    let [x, y, z] = [p.x, p.y, p.z].map(|c| if c.abs() < 5e-4 { 0.0 } else { c });
    format!("({x:.3}, {y:.3}, {z:.3})")
}

/// The places of `body` that `e` names, its own before its cause's. A cause can name a part of a body
/// made on the way, which is left out.
fn places(body: &ScxBody, e: &InsertError) -> Vec<Place> {
    let point =
        |p: Point3| Place { on: PlaceOn::Operand(0), point: Some(Vec3::new(p.x, p.y, p.z)).filter(|p| p.is_finite()), edge: None, face: None };
    let mut places = Vec::new();
    // scx doesn't list the point of a break through a wall among its places.
    if let InsertError::BreaksThrough(through) = e {
        places.push(point(through.at()));
    }
    for locus in e.loci() {
        let place = match locus {
            Locus::Point(p) => Some(point(p)),
            Locus::Entity(Entity::Edge(e)) => body.ids().edge(e).is_ok().then(|| warned::edge(body, e)),
            Locus::Entity(Entity::Face(f)) => body.ids().face(f).is_ok().then(|| warned::face(body, f)),
            Locus::Entity(Entity::Vertex(v)) => body.brep().vertex(v).map(|v| point(v.point())),
            _ => None,
        };
        places.extend(place.filter(|p| !places.contains(p)));
    }
    places
}

fn located(error: BackendError, at: Vec<Place>) -> BackendError {
    if at.is_empty() { error } else { BackendError::Located { error: Box::new(error), at } }
}
