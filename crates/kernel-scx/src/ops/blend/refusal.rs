//! scx's refusal of a blend, sorted once for both the kernel's errors ([`super::imp`]) and the
//! held kernel's ([`super::held`]), so the two cannot drift apart.
//!
//! Decision 38 (`docs/scx-behaviour-decisions.md`): a refusal of the input's geometry is shown
//! as a refusal with scx's own reason (a blend too large for its faces, a knife edge, faces that
//! fold, a rail that grazes an edge); "unported" is kept for what scx does not build yet.

use scx_blend::{GeomError, InsertError, PlanError, TraceError};
use scx_num::error::ErrorKind;

use crate::failure::location::{Placed, Site, place};

/// What became of a blend scx refused.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Refusal {
    /// Too large for the faces around it: the words, and the largest size scx names that
    /// builds (mm), where it names one (for a chamfer by two sides, none: its fit is a scale).
    TooLarge { why: String, largest: Option<f64> },
    /// Too small to change the part.
    TooSmall(String),
    /// The input's geometry refuses the blend, in scx's own words.
    Refused(String),
    /// What scx does not build yet.
    Unported(String),
    /// Stopped.
    Cancelled,
    /// scx's budget ran out.
    Exhausted(String),
    /// Any other failure (a defect in scx).
    Failed(String),
}

/// The word for a blend's size: a chamfer's distance, a chord round's width, a round's radius.
pub(super) fn size_word(what: &str) -> &'static str {
    if what.contains("chamfer") {
        "distance"
    } else if what.contains("chord") {
        "chord width"
    } else {
        "radius"
    }
}

/// The trace's cause, where the plan refused a chain or an edge for one.
fn trace_cause(e: &InsertError) -> Option<&TraceError> {
    match e {
        InsertError::Plan(PlanError::Trace { cause, .. } | PlanError::Read { cause, .. }) => Some(cause),
        InsertError::EndFaces { cause, .. } => trace_cause(cause),
        _ => None,
    }
}

/// Why scx's refusal `e` of a `what` has no room, where that is one of [`NO_ROOM_REASONS`], by the
/// refusal's type: what is said in place of scx's words. `None` for any other refusal, also
/// [`InsertError::TooLarge`], which doesn't tell which of main's reasons it stands for.
///
/// [`NO_ROOM_REASONS`]: crate::blend::NO_ROOM_REASONS
fn no_room(what: &str, e: &InsertError) -> Option<String> {
    use crate::blend::{AS_WIDE_AS_A_FACE, BREAKS_THROUGH, CUTS_THE_PART, INTO_MATERIAL, KEEPS_NO_EDGE};
    let trace = |cause: &TraceError| match cause {
        TraceError::OffsetCollapses { .. } if what.contains("chamfer") => {
            Some(format!("the offset {AS_WIDE_AS_A_FACE} it runs along, so the chamfer cannot end at the edge's end"))
        }
        TraceError::OffsetCollapses { .. } => {
            Some(format!("the ball {AS_WIDE_AS_A_FACE} it rolls on, so its centre stays put and the round cannot end at the edge's end"))
        }
        TraceError::StandsStill { .. } => Some(format!("the ball {AS_WIDE_AS_A_FACE} it rolls on, so its centre stays put")),
        _ => None,
    };
    match e {
        InsertError::BreaksThrough(_) => Some(BREAKS_THROUGH.into()),
        InsertError::RimPinch { .. } => Some(CUTS_THE_PART.into()),
        InsertError::IntoMaterial { .. } => Some(INTO_MATERIAL.into()),
        InsertError::RimCone { cause: scx_blend::RimConeError::RunsIntoMaterial { at }, .. } => {
            Some(format!("{INTO_MATERIAL}, at ({:.3}, {:.3}, {:.3})", at.x, at.y, at.z))
        }
        InsertError::Unrolled { why: scx_blend::RollWhy::KeepsNothing { .. }, .. } => Some(KEEPS_NO_EDGE.into()),
        _ => trace_cause(e).and_then(trace),
    }
}

/// Whether a trace cause scx files as not built ([`ErrorKind::Unsupported`]) is the input's
/// geometry all the same: a round that fades where the faces touch, a face with no normal at
/// the edge, faces that meet tangentially at an end, a closed rail across a face's own seam,
/// stations' planes that fold, setbacks not shown to stay in their wedge, and a rail that
/// leaves its face where no boundary edge is crossed cleanly or that grazes one. scx files the
/// other geometric causes (a knife edge, osculating faces, a wedge that turns over, ...) as
/// [`ErrorKind::Refused`] itself since PF3727. The rest (a roll-on piece, a crease on a closed
/// chain, a procedural face, a station or rail span not certified, a march that stalls, ...)
/// stay unported.
fn geometric(cause: &TraceError) -> bool {
    matches!(
        cause,
        TraceError::RoundFades { .. }
            | TraceError::NoFoot { .. }
            | TraceError::TangentEnd { .. }
            | TraceError::AtSeam { .. }
            | TraceError::Folds { .. }
            | TraceError::LeavesWedge { .. }
            | TraceError::NoCrossing { .. }
            | TraceError::Grazing { .. }
    )
}

/// scx's refusal `e` of a blend (`what`: "fillet", "chamfer", "chord fillet", …), recorded as
/// this thread's failed call. `scale`: a chamfer by two sides, whose largest fit is a scale of its
/// distances rather than one size. `brep` is the body blended, for the place of the edge that a
/// blend is too large for.
pub(super) fn sort_on(brep: Option<&scx_brep::Brep>, what: &str, scale: bool, e: &InsertError) -> Refusal {
    crate::failure::record_blend(e);
    let refusal = sorted(brep, what, scale, e);
    // The words this failure becomes, kept with its code: only an error carrying them is it.
    if let Refusal::TooLarge { why, .. }
    | Refusal::TooSmall(why)
    | Refusal::Refused(why)
    | Refusal::Unported(why)
    | Refusal::Exhausted(why)
    | Refusal::Failed(why) = &refusal
    {
        crate::failure::said(why);
    }
    refusal
}

/// [`sort_on`], where no body is at hand.
#[cfg(test)]
fn sort(what: &str, scale: bool, e: &InsertError) -> Refusal {
    sort_on(None, what, scale, e)
}

/// A size (mm) scx names, as it is told: down to the six decimals shown, never up: a size above the
/// limit is refused when it is typed, and the Fillet dialog's button reads it back off the words. The
/// refusal keeps the size itself beside its words.
fn readable(limit: f64) -> f64 {
    let down = (limit * 1e6 * (1.0 + 1e-12)).floor() / 1e6;
    if down.is_finite() && down > 0.0 { down } else { limit }
}

/// Which edge of `brep` is meant, in the words the application reads its place from:
/// ", at the edge at (x, y, z)", its middle, and that place. Empty where that is not known.
fn at_edge(brep: Option<&scx_brep::Brep>, edge: scx_brep::EdgeId) -> (String, Placed) {
    let shown = |v: f64| if v.abs() < 5e-4 { 0.0 } else { v };
    brep.and_then(|b| scx_bodyq::edge_middle(b, edge))
        .filter(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite())
        .map(|p| place(format!(", at the edge at ({:.3}, {:.3}, {:.3})", shown(p.x), shown(p.y), shown(p.z)), Site::at([p.x, p.y, p.z])))
        .unwrap_or_default()
}

/// The place the words of a blend too large for its faces name ([`at_edge`]); none for any other refusal.
pub(super) fn edge_place(brep: &scx_brep::Brep, e: &InsertError) -> Placed {
    match e {
        InsertError::TooLarge { edge, .. } => at_edge(Some(brep), *edge).1,
        _ => Placed::default(),
    }
}

thread_local! {
    /// The refusal [`log_refused`] wrote last on this thread.
    static LOGGED: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// Writes scx's refusal to the log in its own words, with its name and, where it has one, its plan
/// row (APP-110: also a refusal without a row, or the log can't say what a message came from). A
/// preview that asks for the same blend again is refused again: the same refusal is written once.
/// A stop is no refusal.
fn log_refused(what: &str, e: &InsertError) {
    if e.kind() == ErrorKind::Cancelled {
        return;
    }
    let row = e.row().map(|row| format!(", row {row}")).unwrap_or_default();
    let line = format!("scx refused the {what} ({}{row}): {e}", e.name());
    let repeated = LOGGED.try_with(|last| last.replace(line.clone()) == line).unwrap_or(false);
    if !repeated {
        log::info!("{line}");
    }
}

/// [`sort_on`]'s refusal, before its words are kept.
fn sorted(brep: Option<&scx_brep::Brep>, what: &str, scale: bool, e: &InsertError) -> Refusal {
    // scx's plan row stays in the log and the failure's code, never in the user's words.
    log_refused(what, e);
    let shown = no_room(what, e).unwrap_or_else(|| without_row_codes(&e.to_string()));
    let word = size_word(what);
    let fit = |fits: f64| (!scale).then_some(fits);
    let too_large = |why: String, largest: Option<f64>| Refusal::TooLarge { why, largest };
    match e {
        InsertError::TooLarge { edge, fits, .. } => {
            // scx names 0 where it knows no size that builds: then none is offered.
            let builds = (*fits > 0.0).then_some(*fits);
            let note = match builds {
                Some(size) if scale => format!("; {} on the larger side", crate::blend::built_fit_note("size", size)),
                Some(size) => format!("; {}", crate::blend::built_fit_note(word, readable(size))),
                None => String::new(),
            };
            let (at, _) = at_edge(brep, *edge);
            too_large(format!("the {what} is larger than the faces beside its edges allow{at}{note}"), builds)
        }
        InsertError::BandsCross { .. } => too_large(
            format!("the {what} is larger than the faces beside its edges allow: the blends of two edges overlap on a face they share ({shown})"),
            None,
        ),
        InsertError::BreaksThrough(b) => {
            // scx names the opening radius less the pin's fit margin (BDF3, `BreaksThrough::fit`):
            // worded as the pin's NoRoom/TooLarge, a size it builds at.
            let largest = b.fit().map(scx_num::units::Length::mm);
            let note = largest.map(|f| format!("; {}", crate::blend::built_fit_note(word, readable(f)))).unwrap_or_default();
            let at = b.at();
            let at = format!("({:.3}, {:.3}, {:.3})", at.x, at.y, at.z);
            too_large(format!("the {what} is larger than the faces beside its edges allow, at {at}: {shown} and open the part{note}"), largest)
        }
        InsertError::TooSmall { .. } => Refusal::TooSmall(format!("the {what} is too small to change the part ({shown})")),
        // A blend wider than a face curving tighter than it, or than a face as wide as it, or
        // past the part beside its run-on, or whose rolling ball folds over itself: too large,
        // scx naming the size that fits.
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
        ) if *fits > 0.0 => {
            let note = if scale { String::new() } else { format!("; {}", crate::blend::built_fit_note(word, readable(*fits))) };
            too_large(format!("the {what} is larger than the faces beside its edges allow ({shown}){note}"), fit(*fits))
        }
        // The same refusals where scx names no size that builds (PF3343: a fit is named only
        // where the blend builds at it): still too large, with no size offered.
        InsertError::Plan(PlanError::Trace {
            cause: TraceError::TooTight { .. } | TraceError::OffsetCollapses { .. } | TraceError::RollsPastEnd { .. },
            ..
        }) => too_large(format!("the {what} is larger than the faces beside its edges allow ({shown})"), None),
        // A varying round whose balls fold over one another: its radius is too large there.
        InsertError::Plan(PlanError::Trace { cause: TraceError::Blend { cause: scx_surface::blend::BlendError::BallsFold { .. } }, .. }) => {
            too_large(format!("the {what} is larger than the faces beside its edges allow ({shown})"), None)
        }
        // A blend that runs on past the face it ends on, or past that face's side edge, is
        // too large, and scx names the size below which it ends there.
        InsertError::Geom { cause: GeomError::PassesOverEndFace { fits, .. }, .. } if *fits > 0.0 => too_large(
            format!(
                "the {what} is larger than the faces beside its edges allow: the round passes over the face it ends on ({shown}); {}",
                crate::blend::built_fit_note(word, readable(*fits))
            ),
            Some(*fits),
        ),
        InsertError::Geom { cause: GeomError::PastSideEdge { fits, .. } | GeomError::OverflowsSideEdge { fits, .. }, .. } if *fits > 0.0 => {
            too_large(
                format!(
                    "the {what} is larger than the faces beside its edges allow: it runs past the side edge of the face it ends on ({shown}); \
                 only a {word} below {} mm can end there",
                    crate::blend::trimmed_mm(*fits)
                ),
                None,
            )
        }
        // A lone round bigger than a face beside its edge that keeps the face's far edge (scx's
        // default, PF3892) and whose region or Boolean does not finish: the input's geometry
        // refuses keeping that edge, so a refusal in scx's words, whatever kind scx files the
        // cause as; a stop or a spent budget stays what it is.
        InsertError::KeptEdge { .. } => match e.kind() {
            ErrorKind::Cancelled => Refusal::Cancelled,
            ErrorKind::Exhausted => Refusal::Exhausted(failed_words(what, e, e.name())),
            ErrorKind::Refused | ErrorKind::Unsupported | ErrorKind::Defect => Refusal::Refused(refused_words(what, e, e.name())),
        },
        // A smaller round whose edge the larger rounds beside it take whole runs on along their
        // mitre (scx PF10876): where that does not finish, the part's shape there refuses it.
        InsertError::EdgeUsedUp { .. } => match e.kind() {
            ErrorKind::Cancelled => Refusal::Cancelled,
            ErrorKind::Exhausted => Refusal::Exhausted(failed_words(what, e, e.name())),
            ErrorKind::Refused | ErrorKind::Unsupported | ErrorKind::Defect => Refusal::Refused(format!(
                "the larger blends beside one of the {what}'s edges take that edge whole, and the {what} could not be carried on past it: leave that edge out, or use a smaller {word} on the edges beside it ({shown}, {})",
                e.name()
            )),
        },
        // Two rounds made before touch along a line that ends on this edge (scx PF10807).
        InsertError::TouchLine { at, .. } => Refusal::Refused(format!(
            "the {what} can't end at ({:.3}, {:.3}, {:.3}): two rounds touch along a line there and leave no wall between them to end on; make those rounds a little smaller ({})",
            at.x,
            at.y,
            at.z,
            e.name()
        )),
        // What a chamfer leaves of the part would hold together at points alone.
        InsertError::RimPinch { at, .. } => Refusal::Refused(format!(
            "the {what} is too large here: {shown}, or what it leaves would hold together only at points, as at ({:.3}, {:.3}, {:.3}); use a smaller {word} ({})",
            at.x,
            at.y,
            at.z,
            e.name()
        )),
        // A corner style the user chose that scx does not build there, or a corner picked for a
        // style that is no corner of the blend: the choice's own refusal, its reason named.
        InsertError::Fill { cause: scx_blend::FillError::RollingBall { why, .. }, .. } => {
            Refusal::Refused(format!("the {what}'s rolling-ball corner cannot be built: {} ({})", without_row_codes(&why.to_string()), why.name()))
        }
        InsertError::Fill { cause: scx_blend::FillError::Setback { why, .. }, .. } => {
            Refusal::Refused(format!("the {what}'s setback corner cannot be built: {} ({})", without_row_codes(&why.to_string()), why.name()))
        }
        // A chamfer that would run on past its edge's end (as a round does) where the strip it
        // leaves has nothing to lie on (PF7133): the part's shape there refuses it.
        InsertError::StripLift { .. } => {
            Refusal::Refused(format!("the {what} can't be carried on past the end of this edge ({shown}, {})", e.name()))
        }
        // Chamfers that cover another picked edge whole are cut apart, and what they leave is
        // intersected (scx PF7628): where that does not finish, the picked edges are the way round it.
        InsertError::CrossingPasses { .. } if matches!(e.kind(), ErrorKind::Refused | ErrorKind::Unsupported) => Refusal::Refused(format!(
            "the {what} covers another picked edge whole, and the two could not be joined there: pick fewer edges or use a smaller {word} ({shown}, {})",
            e.name()
        )),
        // The rule asked for an end (scx PF9234, decision 206): the end's place goes with the refusal.
        InsertError::EndStyle { why, .. } => Refusal::Refused(format!("the {what} can't end as asked there: {} ({})", end_words(why), why.code())),
        InsertError::RunOn { why, .. } => Refusal::Refused(format!(
            "the {what} can't run on past the end of this edge: {}choose Stop at Edge's End there ({})",
            run_on_words(what, *why),
            why.code()
        )),
        // What stands on the material the blend takes (scx PF8065), and a peg or a rib that stands out of
        // a cut the blend reaches (scx PF12377).
        InsertError::Kept { cause: scx_blend::KeepError::SupportTaken { .. }, .. }
        | InsertError::WholeRim { cause: scx_blend::KeepError::SupportTaken { .. }, .. } => {
            let why = format!(
                "the {what} would take away all the material under the boss that stands beside the edge; use a smaller {word}, or add the boss after the {what}"
            );
            if what.contains("chamfer") {
                Refusal::Refused(why)
            } else {
                too_large(format!("the {what} is larger than the faces beside its edges allow: {why}"), None)
            }
        }
        InsertError::Kept { cause: scx_blend::KeepError::StandsInCut { .. }, .. } => Refusal::Refused(format!(
            "the {what} reaches a part that stands out of a cut beside the edge: use a smaller {word}, or make the {what} before that part ({})",
            e.name()
        )),
        // An upper bound, so no size that fits is promised (scx's RollWhy::Outgrown).
        InsertError::Unrolled { why: scx_blend::RollWhy::Outgrown { most, .. }, .. } => Refusal::Refused(format!(
            "the {what} is too large for the face it would run on to past a smooth edge: no {word} above {} mm touches both sides there ({})",
            crate::blend::trimmed_mm(*most),
            e.name()
        )),
        InsertError::Unrolled { why: scx_blend::RollWhy::EndUnread { .. }, .. } => Refusal::Refused(format!(
            "it can't be told where the {what} ends at the face past the end of its edge: use a slightly different {word} ({})",
            e.name()
        )),
        InsertError::Unrolled { why: scx_blend::RollWhy::FarEdge { .. }, .. } => Refusal::Refused(format!(
            "the {what} is wider than a face beside its edge, and can't keep that face's far edge where it also stops at the edge's end: let it roll past the far edge, or use a smaller {word} ({})",
            e.name()
        )),
        InsertError::Unrolled { why: scx_blend::RollWhy::Interacts { .. }, .. } => Refusal::Refused(format!(
            "the {what} of an edge runs past a face that the {what} of another picked edge changes too: leave this edge out, or use a smaller {word} ({})",
            e.name()
        )),
        InsertError::CornerPick { why, .. } => {
            Refusal::Refused(format!("the {what}'s corner style cannot be used: {} ({})", without_row_codes(&why.to_string()), why.code()))
        }
        _ => {
            let cause = trace_cause(e);
            // The trace's own cause names the refusal (the plan's name is only "plan_trace").
            let name = cause.map_or(e.name(), TraceError::name);
            // An open rim, as the pin explains it: what to pick instead, then scx's words.
            if let Some(why @ TraceError::NotTwoFaces { .. }) = cause {
                return Refusal::Refused(format!("{OPEN_RIM} ({}, {name})", without_row_codes(&why.to_string())));
            }
            match e.kind() {
                ErrorKind::Refused => Refusal::Refused(refused_words(what, e, name)),
                ErrorKind::Unsupported if cause.is_some_and(geometric) => Refusal::Refused(refused_words(what, e, name)),
                ErrorKind::Unsupported => Refusal::Unported(failed_words(what, e, name)),
                ErrorKind::Cancelled => Refusal::Cancelled,
                ErrorKind::Exhausted => Refusal::Exhausted(failed_words(what, e, name)),
                ErrorKind::Defect => Refusal::Failed(failed_words(what, e, name)),
            }
        }
    }
}

/// Why an end can't take the style asked there, in the user's words.
fn end_words(why: &scx_blend::EndAtWhy) -> String {
    use scx_blend::{EndAtWhy, NoChoice};
    match why {
        EndAtWhy::Twice => "the end is given two settings".into(),
        EndAtWhy::NotPicked => "its edge is not one of the edges picked".into(),
        EndAtWhy::Closed => "the edge runs round in a loop, so it has no end".into(),
        EndAtWhy::NotAnEnd => "another picked edge goes on from that point, so nothing ends there".into(),
        EndAtWhy::NoChoice(NoChoice::EndsOnFace) => {
            "Run On would change nothing, as the part does not go on past the end: leave that end at Stop at Edge's End".into()
        }
        EndAtWhy::NoChoice(NoChoice::SheetEdge) => "Run On would change nothing, as the surface ends there".into(),
        EndAtWhy::NoChoice(NoChoice::EndsOnWall) => "Run On would change nothing, as a wall ends the edge there".into(),
        EndAtWhy::NoChoice(NoChoice::NotFollowed) => "the opening widens behind the wall there, and Run On can't follow it with this blend: choose Stop at Edge's End there. Run On takes one constant size on an edge without a seam at its end".into(),
        EndAtWhy::NoChoice(NoChoice::BehindUnread) => "what is behind the wall there could not be read, so Run On can't be used: choose Stop at Edge's End there".into(),
        EndAtWhy::NoChoice(NoChoice::RiseNotFollowed) => "the top rises beside that end, and Run On can't follow it with this blend: choose Stop at Edge's End there. Run On takes one constant size, and a top that is flat where the blend reaches it".into(),
        EndAtWhy::Unread(cause) => format!("what is past the end could not be read ({})", without_row_codes(&cause.to_string())),
        EndAtWhy::RuleBefore(_) => {
            "it is set to Automatic, whose shape there neither Stop at Edge's End nor Run On gives, while another end is set to one of them: set this end too".into()
        }
        other => without_row_codes(&other.to_string()),
    }
}

/// Why a `what` can't run on past an end, in the user's words, up to the advice to stop there: with what
/// else helps, where something does.
fn run_on_words(what: &str, why: scx_blend::RunOnWhy) -> String {
    use scx_blend::RunOnWhy;
    let instead = match why {
        RunOnWhy::NotCut => format!("give each picked edge a {what} of its own, or "),
        RunOnWhy::OverOpening => format!("make a {what} of its own for each of the two, or "),
        RunOnWhy::TakesOtherEnd => "give every end the same setting, or ".into(),
        _ => String::new(),
    };
    let reason = match why {
        RunOnWhy::NotStraight => "that takes a straight edge between two flat faces".into(),
        RunOnWhy::Unbacked => "this inside edge is filled, and past its end the part does not stand behind the fill on both sides".into(),
        RunOnWhy::Section => "that takes a chamfer or a round of one constant radius, small enough for the faces there".into(),
        RunOnWhy::MeetsOtherBlend => "it would cut into what another picked edge fills there, or how the two bend is not clear".into(),
        RunOnWhy::OtherEnd => "the edge's other end is neither square nor on a flat face".into(),
        RunOnWhy::NotFlat => "a face beside the edge can't be read as flat".into(),
        RunOnWhy::MeetsWall => "a wall or a boss stands in its way".into(),
        RunOnWhy::NoOuterSide => "the part widens there, with no outer side for the cut to end at".into(),
        RunOnWhy::NotCut => "the cut past the end could not be made".into(),
        RunOnWhy::OverOpening => format!("one end would follow an opening and another go straight on, and one {what} can't do both"),
        RunOnWhy::TakesOtherEnd => "running on at another end would change the cut there".into(),
        RunOnWhy::RiseNotCut => "the top rises beside the end, and an opening in the wall under it is in the way".into(),
        other => without_row_codes(&other.to_string()),
    };
    format!("{reason}; {instead}")
}

/// The refusal of a blend on an edge where three faces or more meet: scx's own refusal names
/// the edge and that it is not between two faces, or that its faces (a sheet's) bound no wedge a
/// blend could be on. `None` for any other refusal.
pub(super) fn of_many_faces(brep: &scx_brep::Brep, what: &str, e: &InsertError) -> Option<String> {
    let edge = match (e, trace_cause(e)) {
        (InsertError::Wedge { edge, why: scx_blend::WedgeWhy::NoOrder }, _) | (_, Some(TraceError::NotTwoFaces { edge })) => *edge,
        _ => return None,
    };
    let faces = crate::scx::many_faces::on(brep, edge)?;
    Some(format!("This edge joins {faces}. The {what} needs an edge between two faces only."))
}

/// The pin's words for a blend on an edge of one face only (a sheet's open rim).
const OPEN_RIM: &str = "This open rim belongs to only one face. Pick an edge shared by two faces, or thicken the surface first.";

/// A refusal of the geometry: what cannot be built, scx's reason, and scx's name for it.
fn refused_words(what: &str, e: &InsertError, name: &str) -> String {
    // A variable radius that is zero where its round has no end to close at: on a rim that closes on
    // itself, or beside other picked edges' rounds.
    if let Some(TraceError::Size { cause: scx_blend::SizeError::LawNotPositive { .. }, .. }) = trace_cause(e) {
        return format!(
            "the {what} cannot be built: the radius falls to zero where its round can't end in a point. It may be zero only at an end of an open edge that no other round of the same fillet meets"
        );
    }
    let reason = match e {
        _ if no_room(what, e).is_some() => no_room(what, e).unwrap_or_default(),
        // The cause itself, without the plan's "a chain of ask 0: ".
        InsertError::Plan(PlanError::Trace { cause, .. }) => cause.to_string(),
        e => e.to_string(),
    };
    let reason = without_row_codes(&reason);
    format!("the {what} cannot be built on the faces beside its edge: {reason} ({name})")
}

/// What scx does not build, or failed at, and its name. The plan row that builds it is for
/// scx and the log (and the failure's code, [`crate::failure::record_blend`]), not the user's
/// words.
fn failed_words(what: &str, e: &InsertError, name: &str) -> String {
    let reason = no_room(what, e).unwrap_or_else(|| without_row_codes(&e.to_string()));
    format!("scx refuses the {what} ({name}): {reason}")
}

/// `text` without scx's plan-row codes (" (row BL16)"): a row says where scx's plan builds a
/// case, which is for scx and the log, never for the user. scx's `InsertError` still writes
/// them into its message (scx PF4690 moves them out); they are taken out here until then.
pub(crate) fn without_row_codes(text: &str) -> String {
    const MARK: &str = " (row ";
    let code = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(MARK) {
        let (before, from) = rest.split_at(at);
        let after = from.get(MARK.len()..).unwrap_or_default();
        out.push_str(before);
        match after.find(')') {
            Some(end) if end > 0 && after.get(..end).is_some_and(|r| r.chars().all(code)) => {
                rest = after.get(end + 1..).unwrap_or_default();
            }
            _ => {
                out.push_str(MARK);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use scx_num::vector3d::Point3;

    /// An edge id of a real body, for refusals built by hand.
    fn an_edge() -> scx_brep::EdgeId {
        let cube = crate::box_solid(solidcraft_values::Vec3::new(0.0, 0.0, 0.0), solidcraft_values::Vec3::new(1.0, 1.0, 1.0)).unwrap();
        cube.scx().unwrap().edges().next().unwrap().id()
    }

    fn traced(cause: TraceError) -> InsertError {
        InsertError::Plan(PlanError::Trace { ask: 0, cause })
    }

    /// Every geometric trace cause is a refusal naming scx's reason and the cause's own name,
    /// never "unported" or "not supported"; what scx truly does not build stays unported.
    #[test]
    fn geometric_trace_causes_are_refusals_in_scxs_words() {
        let edge = an_edge();
        let face = crate::box_solid(solidcraft_values::Vec3::new(0.0, 0.0, 0.0), solidcraft_values::Vec3::new(1.0, 1.0, 1.0))
            .unwrap()
            .scx()
            .unwrap()
            .faces()
            .next()
            .unwrap()
            .id();
        let at = Point3::new(1.0, 2.0, 3.0);
        for cause in [
            TraceError::KnifeEdge { edge },
            TraceError::Osculating { edge },
            TraceError::RoundFades { edge, at },
            TraceError::NoFoot { edge, face },
            TraceError::TangentEnd { edge, t: 0.5 },
            TraceError::AtSeam { edge, face },
            TraceError::Folds { edge, t: 0.5 },
            TraceError::LeavesWedge { edge, t: [0.0, 1.0], turns: true },
            TraceError::LeavesWedge { edge, t: [0.0, 1.0], turns: false },
            TraceError::NoCrossing { edge, face },
            TraceError::Grazing { edge, boundary: edge },
            TraceError::NotTwoFaces { edge },
            TraceError::StartsOutside { edge, face },
            TraceError::ContinuesTangentially { edge, boundary: edge, next: edge },
        ] {
            for e in [traced(cause), InsertError::Plan(PlanError::Read { edge, cause })] {
                let Refusal::Refused(words) = sort("fillet", false, &e) else { panic!("{cause:?}: {:?}", sort("fillet", false, &e)) };
                assert!(words.contains(&cause.to_string()), "{words}");
                assert!(words.contains(cause.name()), "{words}");
                assert!(!words.contains("unported") && !words.contains("not supported") && !words.contains("ask 0"), "{words}");
            }
        }
        for cause in [TraceError::RollOn { edge, boundary: edge, face }, TraceError::Procedural { face }] {
            assert!(matches!(sort("fillet", false, &traced(cause)), Refusal::Unported(_)), "{cause:?}");
        }
    }

    /// A chamfer that can't run on past its edge's end (PF7133) is a refusal of the part's shape in
    /// the user's words, though scx files it as not built; its name stays in them for a report.
    #[test]
    fn a_chamfer_that_cannot_run_on_past_its_edge_is_a_refusal() {
        let cube = crate::box_solid(solidcraft_values::Vec3::new(0.0, 0.0, 0.0), solidcraft_values::Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let face = cube.scx().unwrap().faces().next().unwrap().id();
        let e = InsertError::StripLift { face, edge: an_edge() };
        let Refusal::Refused(words) = sort("chamfer", false, &e) else { panic!("{:?}", sort("chamfer", false, &e)) };
        assert!(words.starts_with("the chamfer can't be carried on past the end of this edge"), "{words}");
        assert!(words.contains(e.name()) && !words.contains("unported"), "{words}");
    }

    /// Every refusal of an end's style and of a run-on (scx PF9234, decision 206) is worded for the
    /// user, with its code, never as something unported; the settings are called what the window
    /// calls them.
    #[test]
    fn a_refused_end_says_why_in_plain_words() {
        use scx_blend::{EndAtWhy, EndStyle, NoChoice, OldRule, RunOnWhy};
        let cube = crate::box_solid(solidcraft_values::Vec3::new(0.0, 0.0, 0.0), solidcraft_values::Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let vertex = cube.scx().unwrap().vertices().next().unwrap().id();
        let edge = an_edge();
        let unread = PlanError::Read { edge, cause: TraceError::NoEdge { edge } };
        let mut seen = std::collections::BTreeSet::new();
        for (why, says) in [
            (EndAtWhy::Twice, "two settings"),
            (EndAtWhy::NotPicked, "not one of the edges picked"),
            (EndAtWhy::Closed, "loop"),
            (EndAtWhy::NotAnEnd, "nothing ends there"),
            (EndAtWhy::NoChoice(NoChoice::EndsOnFace), "does not go on past the end"),
            (EndAtWhy::NoChoice(NoChoice::SheetEdge), "the surface ends there"),
            (EndAtWhy::NoChoice(NoChoice::EndsOnWall), "a wall ends the edge"),
            (EndAtWhy::NoChoice(NoChoice::NotFollowed), "choose Stop at Edge's End there"),
            (EndAtWhy::NoChoice(NoChoice::BehindUnread), "behind the wall there could not be read"),
            (EndAtWhy::NoChoice(NoChoice::RiseNotFollowed), "the top rises beside that end"),
            (EndAtWhy::Unread(Box::new(unread)), "could not be read"),
            (EndAtWhy::RuleBefore(OldRule::NoEquivalent { nearest: EndStyle::Square }), "set this end too"),
        ] {
            let code = why.code();
            let Refusal::Refused(words) = sort("chamfer", false, &InsertError::EndStyle { edge, vertex, why }) else { panic!("{code}") };
            assert!(words.starts_with("the chamfer can't end as asked there: ") && words.contains(says) && words.contains(code), "{words}");
            assert!(seen.insert(words));
        }
        for (why, says) in [
            (RunOnWhy::NotStraight, "straight edge between two flat faces"),
            (RunOnWhy::Unbacked, "stand behind the fill"),
            (RunOnWhy::Section, "one constant radius"),
            (RunOnWhy::MeetsOtherBlend, "another picked edge"),
            (RunOnWhy::OtherEnd, "other end"),
            (RunOnWhy::NotFlat, "read as flat"),
            (RunOnWhy::MeetsWall, "a wall or a boss"),
            (RunOnWhy::NoOuterSide, "no outer side"),
            (RunOnWhy::NotCut, "give each picked edge a fillet of its own, or choose"),
            (RunOnWhy::OverOpening, "make a fillet of its own for each of the two, or choose"),
            (RunOnWhy::TakesOtherEnd, "give every end the same setting, or choose"),
            (RunOnWhy::RiseNotCut, "the top rises beside the end"),
        ] {
            let e = InsertError::RunOn { edge, vertex, why };
            let Refusal::Refused(words) = sort("fillet", false, &e) else { panic!("{why:?}") };
            assert!(words.contains(says) && words.contains(why.code()) && words.contains("choose Stop at Edge's End"), "{words}");
            assert!(seen.insert(words));
        }
    }

    /// A lone round that keeps a face's far edge and does not finish (PF3892) is a refusal of
    /// the geometry in scx's words and name, even where scx files its cause as a defect; a stop
    /// stays a stop.
    ///
    /// Test change (round 24, BL16 user report): scx writes this refusal's row "(row PF3892)"
    /// into its message; the row is no longer part of the user's words (it is in the log and the
    /// failure's code), so the words carry scx's name and not the row.
    #[test]
    fn a_kept_edge_that_does_not_finish_is_a_refusal() {
        let e = InsertError::KeptEdge { chain: 0, cause: scx_blend::CreaseError::NoRound };
        assert!(e.to_string().contains("(row PF3892)"), "scx writes the row into its message: {e}");
        let Refusal::Refused(words) = sort("fillet", false, &e) else { panic!("{:?}", sort("fillet", false, &e)) };
        assert!(words.contains("blend_kept_edge") && !words.contains("PF3892") && !words.contains("(row"), "{words}");
        assert!(!words.contains("unported") && !words.contains("scx refuses"), "{words}");
        let stopped = InsertError::KeptEdge { chain: 0, cause: scx_blend::CreaseError::Stopped };
        assert_eq!(sort("fillet", false, &stopped), Refusal::Cancelled);
    }

    /// The refusals scx names beside rounds that take an edge whole (PF10876), that touch along a line
    /// (PF10807), and of a chamfer that leaves the part joined at points: the part's shape, in the
    /// user's words, with the place where scx gives one and never a row; a stop stays a stop.
    #[test]
    fn rounds_that_use_up_an_edge_or_touch_are_refused_in_plain_words() {
        let cube = crate::box_solid(solidcraft_values::Vec3::new(0.0, 0.0, 0.0), solidcraft_values::Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let vertex = cube.scx().unwrap().vertices().next().unwrap().id();
        let edge = an_edge();
        let at = scx_num::vector3d::Point3::new(1.0, 2.0, 3.5);
        for (what, e, says) in [
            ("fillet", InsertError::EdgeUsedUp { edge, cause: scx_blend::CreaseError::NoRound }, "leave that edge out"),
            ("fillet", InsertError::TouchLine { vertex, at }, "(1.000, 2.000, 3.500)"),
            ("chamfer", InsertError::RimPinch { edge, at }, "(1.000, 2.000, 3.500)"),
        ] {
            let Refusal::Refused(words) = sort(what, false, &e) else { panic!("{:?}", sort(what, false, &e)) };
            assert!(words.contains(says) && words.contains(e.name()), "{words}");
            assert!(!words.contains("(row") && !words.contains("unported"), "{words}");
        }
        let stopped = InsertError::EdgeUsedUp { edge, cause: scx_blend::CreaseError::Stopped };
        assert_eq!(sort("fillet", false, &stopped), Refusal::Cancelled);
    }

    /// scx's refusals that stand for one of main's reasons of too little room give that reason, by their
    /// type; a blend scx only calls too large gives none, and neither does one whose rail leaves its face.
    #[test]
    fn a_blend_that_takes_too_much_of_the_part_says_so_by_its_type() {
        use crate::blend::{AS_WIDE_AS_A_FACE, CUTS_THE_PART, INTO_MATERIAL, NO_ROOM_REASONS};
        let cube = crate::box_solid(solidcraft_values::Vec3::new(0.0, 0.0, 0.0), solidcraft_values::Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let face = cube.scx().unwrap().faces().next().unwrap().id();
        let (edge, at) = (an_edge(), Point3::new(1.0, 2.0, 3.5));
        let words = |what: &str, e: &InsertError| match sort(what, false, e) {
            Refusal::TooLarge { why, .. } | Refusal::Refused(why) | Refusal::Unported(why) => why,
            other => panic!("{other:?}"),
        };
        let cone = InsertError::RimCone { edge, cause: scx_blend::RimConeError::RunsIntoMaterial { at } };
        for (e, reason) in [
            (InsertError::RimPinch { edge, at }, CUTS_THE_PART),
            (InsertError::IntoMaterial { edge, across: edge, face }, INTO_MATERIAL),
            (cone, INTO_MATERIAL),
            (traced(TraceError::OffsetCollapses { edge, face, fits: 0.0 }), AS_WIDE_AS_A_FACE),
            (traced(TraceError::OffsetCollapses { edge, face, fits: 2.0 }), AS_WIDE_AS_A_FACE),
        ] {
            for what in ["fillet", "chamfer"] {
                let said = words(what, &e);
                assert!(said.contains(reason) && !said.contains("(row"), "{what}: {said}");
            }
        }
        let large = InsertError::TooLarge { edge, fits: 0.5, site: None };
        for e in [large, traced(TraceError::BallFolds { edge, radius: 3.0, fits: Some(1.5) })] {
            let said = words("fillet", &e);
            assert!(NO_ROOM_REASONS.iter().all(|r| !said.contains(r)), "{said}");
        }
    }

    /// A ball that folds over itself, scx naming the radius that fits, is too large and names
    /// it; a chamfer by two sides names no single size.
    #[test]
    fn a_ball_that_folds_is_too_large_naming_the_fit() {
        let e = traced(TraceError::BallFolds { edge: an_edge(), radius: 3.0, fits: Some(1.5) });
        let Refusal::TooLarge { why, largest } = sort("fillet", false, &e) else { panic!() };
        assert_eq!(largest, Some(1.5));
        assert_eq!(crate::named_fit(&why), Some(1.5), "{why}");
        let Refusal::TooLarge { largest, .. } = sort("chamfer", true, &e) else { panic!() };
        assert_eq!(largest, None);
        let none = traced(TraceError::BallFolds { edge: an_edge(), radius: 3.0, fits: None });
        assert!(matches!(sort("fillet", false, &none), Refusal::Refused(_)));
    }

    /// A blend too large for its faces says which edge it is too large for, by the edge's middle, in
    /// the words the timeline reads the place from; the size it builds at follows.
    #[test]
    fn a_blend_too_large_names_the_edges_place() {
        let cube = crate::box_solid(solidcraft_values::Vec3::new(0.0, 0.0, 0.0), solidcraft_values::Vec3::new(2.0, 2.0, 2.0)).unwrap();
        let brep = cube.scx().unwrap();
        for edge in brep.edges() {
            let p = scx_bodyq::edge_middle(brep, edge.id()).unwrap();
            let e = InsertError::TooLarge { edge: edge.id(), fits: 0.5, site: None };
            let Refusal::TooLarge { why, largest } = sort_on(Some(brep), "fillet", false, &e) else { panic!() };
            let at = format!("allow, at the edge at ({:.3}, {:.3}, {:.3}); it builds at a radius of 0.5 mm", p.x, p.y, p.z);
            assert!(why.ends_with(&at), "{why}");
            assert_eq!((largest, crate::named_fit(&why)), (Some(0.5), Some(0.5)), "{why}");
        }
    }

    /// The size told is rounded down, never up, to six decimals; the refusal keeps scx's own.
    #[test]
    fn the_size_a_blend_builds_at_is_told_rounded_down() {
        for (limit, told) in [
            (2.9604993, "2.960499"),
            (10.0 / 3.0, "3.333333"),
            (20.0 / 3.0, "6.666666"),
            (3.0, "3"),
            (2.9999999, "2.999999"),
            (0.3, "0.3"),
            (123.96, "123.96"),
        ] {
            let e = InsertError::TooLarge { edge: an_edge(), fits: limit, site: None };
            let Refusal::TooLarge { why, largest } = sort("fillet", false, &e) else { panic!() };
            assert!(why.ends_with(&format!("it builds at a radius of {told} mm")), "{limit}: {why}");
            assert_eq!(largest, Some(limit));
        }
    }

    /// scx's plan row is kept out of the words a timeline shows for a failed blend (the feature's
    /// error and Copy details), and kept in the failure's code: a refusal scx writes "(row BL14g)"
    /// into reads "unported (refused by scx): scx refuses the fillet (blend_crowded): ...", with
    /// no row (round 24, from the BL16 user report).
    #[test]
    fn the_timeline_error_of_a_refused_blend_has_no_row_code() {
        let cube = crate::box_solid(solidcraft_values::Vec3::new(0.0, 0.0, 0.0), solidcraft_values::Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let vertex = cube.scx().unwrap().vertices().next().unwrap().id();
        let e = InsertError::Crowded { vertex };
        assert!(e.to_string().contains("(row BL14g)"), "scx writes the row into its message: {e}");
        crate::failure::clear();
        let error = super::super::imp::refusal(cube.scx().unwrap(), "fillet", false, &e);
        let words = error.to_string();
        assert!(words.contains("blend_crowded") && words.contains("more than three edges"), "{words}");
        assert!(!words.contains("(row") && !words.contains("BL14g"), "no row code in the user's words: {words}");
        let code = crate::failure::code_for(&error).expect("the failure's code");
        assert_eq!((code.operation.as_str(), code.row.as_deref()), ("blend_crowded", Some("BL14g")), "the row stays in the code");
        crate::failure::clear();
    }

    /// Row codes come out wherever scx writes them, and nothing else that reads like one does.
    #[test]
    fn row_codes_come_out_of_scxs_words() {
        assert_eq!(without_row_codes("a rail leaves its face early: x (row BL16)"), "a rail leaves its face early: x");
        assert_eq!(without_row_codes("corner (row BL9); rolled: no (row PT15f), then"), "corner; rolled: no, then");
        assert_eq!(without_row_codes("not built (research 80, BL35j)"), "not built (research 80, BL35j)");
        assert_eq!(without_row_codes("a (row of seats) and (row )"), "a (row of seats) and (row )");
        assert_eq!(without_row_codes(""), "");
    }
}
