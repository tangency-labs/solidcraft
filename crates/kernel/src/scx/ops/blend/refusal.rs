//! scx's refusal of a blend, sorted once for both the kernel's errors ([`super::imp`]) and the
//! held kernel's ([`super::held`]), so the two cannot drift apart.
//!
//! Decision 38 (`docs/scx-behaviour-decisions.md`): a refusal of the input's geometry is shown
//! as a refusal with scx's own reason (a blend too large for its faces, a knife edge, faces that
//! fold, a rail that grazes an edge); "unported" is kept for what scx does not build yet.

use scx_blend::{GeomError, InsertError, PlanError, TraceError};
use scx_num::error::ErrorKind;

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
/// distances rather than one size.
pub(super) fn sort(what: &str, scale: bool, e: &InsertError) -> Refusal {
    crate::failure::record_blend(e);
    let refusal = sorted(what, scale, e);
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

/// [`sort`]'s refusal, before its words are kept.
fn sorted(what: &str, scale: bool, e: &InsertError) -> Refusal {
    // scx's plan row stays in the log and the failure's code, never in the user's words.
    log_refused(what, e);
    let shown = without_row_codes(&e.to_string());
    let word = size_word(what);
    let fit = |fits: f64| (!scale).then_some(fits);
    let too_large = |why: String, largest: Option<f64>| Refusal::TooLarge { why, largest };
    match e {
        InsertError::TooLarge { fits, .. } => {
            // scx names 0 where it knows no size that builds: then none is offered.
            let builds = (*fits > 0.0).then_some(*fits);
            let note = match builds {
                Some(size) if scale => format!("; {} on the larger side", crate::blend::built_fit_note("size", size)),
                Some(size) => format!("; {}", crate::blend::built_fit_note(word, size)),
                None => String::new(),
            };
            too_large(format!("the {what} is larger than the faces beside its edges allow{note}"), builds)
        }
        InsertError::BandsCross { .. } => too_large(
            format!("the {what} is larger than the faces beside its edges allow: the blends of two edges overlap on a face they share ({shown})"),
            None,
        ),
        InsertError::BreaksThrough(b) => {
            // scx names the opening radius less the pin's fit margin (BDF3, `BreaksThrough::fit`):
            // worded as the pin's NoRoom/TooLarge, a size it builds at.
            let largest = b.fit().map(scx_num::units::Length::mm);
            let note = largest.map(|f| format!("; {}", crate::blend::built_fit_note(word, f))).unwrap_or_default();
            let at = b.at();
            let at = format!("({:.3}, {:.3}, {:.3})", at.x, at.y, at.z);
            too_large(
                format!(
                    "the {what} is larger than the faces beside its edges allow, at {at}: the blend would break through a wall into the hollow behind it and open the part ({shown}){note}"
                ),
                largest,
            )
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
            let note = if scale { String::new() } else { format!("; {}", crate::blend::built_fit_note(word, *fits)) };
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
                crate::blend::built_fit_note(word, *fits)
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

/// The refusal of a blend on an edge where three faces or more meet: scx's own refusal names
/// the edge and that it is not between two faces. `None` for any other refusal.
pub(super) fn of_many_faces(brep: &scx_brep::Brep, what: &str, e: &InsertError) -> Option<String> {
    let Some(TraceError::NotTwoFaces { edge }) = trace_cause(e) else { return None };
    let faces = crate::scx::many_faces::on(brep, *edge)?;
    Some(format!("This edge joins {faces}. The {what} needs an edge between two faces only."))
}

/// The pin's words for a blend on an edge of one face only (a sheet's open rim).
const OPEN_RIM: &str = "This open rim belongs to only one face. Pick an edge shared by two faces, or thicken the surface first.";

/// A refusal of the geometry: what cannot be built, scx's reason, and scx's name for it.
fn refused_words(what: &str, e: &InsertError, name: &str) -> String {
    let reason = match e {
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
    format!("scx refuses the {what} ({name}): {}", without_row_codes(&e.to_string()))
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

    /// scx's plan row is kept out of the words a timeline shows for a failed blend (the feature's
    /// error and Copy details), and kept in the failure's code: a refusal scx writes "(row BL14g)"
    /// into reads "unported (scx ScxRefuses): scx refuses the fillet (blend_crowded): ...", with
    /// no row (round 24, from the BL16 user report).
    #[test]
    fn the_timeline_error_of_a_refused_blend_has_no_row_code() {
        let cube = crate::box_solid(solidcraft_values::Vec3::new(0.0, 0.0, 0.0), solidcraft_values::Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let vertex = cube.scx().unwrap().vertices().next().unwrap().id();
        let e = InsertError::Crowded { vertex };
        assert!(e.to_string().contains("(row BL14g)"), "scx writes the row into its message: {e}");
        crate::failure::clear();
        let error = super::super::imp::refusal("fillet", false, &e);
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
