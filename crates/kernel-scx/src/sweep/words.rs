//! What a sweep is refused for and warned of, in the numbers the path was drawn with.

use cad_geom::polyline::{first_plane_ahead, polyline_stop_between};
use scx_brep::op::{Warning, WarningKind};
use scx_make::{LawFault, MakeError, RailFault, Refusal};
use solidcraft_kernel_api::fit::trimmed_mm as mm;
use solidcraft_kernel_api::{BackendError, Note, PathSpan, Vec3};

use super::WHAT;
use crate::drawn::invalid;
use crate::refusal::{not_asked, sorted};
use crate::warned::Said;

/// Places read along each segment of a path, to tell where a rail stops beside it.
const PLACES: usize = 64;

/// scx's refusal `e` of a sweep along `path` by `rails`.
pub(super) fn refused(e: &MakeError, path: &[PathSpan], rails: &[Vec<Vec3>]) -> BackendError {
    let MakeError::Refused(refusal) = e else { return sorted(WHAT, e.kind(), e) };
    let said = match *refusal {
        // scx takes a profile drawn part way along the path back to its start, but not one that follows
        // rails or is kept to a direction.
        Refusal::Placement { offset, .. } if offset > 1e-6 => {
            return not_asked(WHAT, format_args!("the profile of a sweep along rails or to a direction is {} mm from the path's start", mm(offset)));
        }
        Refusal::Law(LawFault::InPathPlane) => {
            "the profile lies in the path's own plane, so carried along the path it would stay in that plane and sweep no volume: draw the profile across the path".to_owned()
        }
        Refusal::Law(LawFault::Rail { rail, fault: RailFault::Short, .. }) => match rails.get(rail).and_then(|r| short_by(path, r)) {
            Some((short, percent)) => format!(
                "a guide rail stops {short} mm short of the path's end (it reaches the path's plane {percent:.1}% of the way along it): the rail has to run the whole length of the path"
            ),
            None => "a guide rail stops short of the path's end: the rail has to run the whole length of the path".to_owned(),
        },
        Refusal::TightArc { piece, radius, reach } => format!(
            "the profile reaches too far into a bend in the path: in piece {} of the path the radius is {} mm and the profile reaches {} mm towards the inside of the bend: keep it within the radius there, or widen the bend",
            piece + 1,
            mm(radius),
            mm(reach)
        ),
        Refusal::MitresMeet { piece } => format!(
            "piece {} of the path is too short for the corners at its two ends: the profile's walls would fold there. Make that piece longer or the profile narrower",
            piece + 1
        ),
        Refusal::ShortPiece { piece, length } => format!(
            "piece {} of the path is too short to sweep: it carries a corner of the profile only {} mm along. Make that piece longer, or leave it out",
            piece + 1,
            mm(length)
        ),
        Refusal::ArcTurn { piece, angle } => format!(
            "the arc in piece {} of the path turns by {}°, a whole turn or nearly one, so the sweep would run into itself: shorten the arc",
            piece + 1,
            mm(angle.to_degrees())
        ),
        Refusal::PiecesMeet { first, second, .. } => format!(
            "the sweep runs into itself: piece {} of the path meets piece {}. Lead the path farther from itself there, or make the profile smaller",
            second + 1,
            first + 1
        ),
        Refusal::PiecesUndecided { first, second } => format!(
            "pieces {} and {} of the path come so near each other that it can't be told whether the sweep runs into itself there. Lead them farther apart, or make the profile smaller",
            first + 1,
            second + 1
        ),
        _ => return sorted(WHAT, e.kind(), e),
    };
    invalid(said)
}

/// How far short of the end of `path` its guide `rail` stops, in mm and as the part of the path it
/// reaches in percent, never rounded up to the whole.
fn short_by(path: &[PathSpan], rail: &[Vec3]) -> Option<(String, f64)> {
    let end = *rail.last()?;
    let at = |i: usize| i as f64 / PLACES as f64;
    let along: Option<Vec<_>> = path.iter().flat_map(|s| (0..=PLACES).map(move |i| s.along(at(i)))).collect();
    let (line, tangents): (Vec<Vec3>, Vec<Vec3>) = along?.into_iter().unzip();
    let (total, stop, _) = polyline_stop_between(&line, &tangents, first_plane_ahead(&line, &tangents, end)?, end);
    let stop = stop.filter(|_| total > 0.0)?;
    let short = format!("{:.3}", total - stop);
    let short = match short.trim_end_matches('0').trim_end_matches('.') {
        "0" => "less than 0.001",
        short => short,
    };
    Some((short.to_owned(), (100.0 * stop / total).clamp(0.0, 99.9)))
}

/// What the warnings of sweeps alone say.
pub(super) fn said(w: &Warning) -> Option<Said> {
    let text = match w.kind {
        WarningKind::CornerNotMitred { corner } => format!(
            "the sweep is not mitred at corner {} of its path: its two sides run into each other there, because the bend beside the corner leaves no room for a mitre",
            corner + 1
        ),
        WarningKind::CornerCutFlat { corner } => format!(
            "the sweep is cut flat at corner {} of its path, where an arc beside the corner bends out of its plane: some of the sweep near the inside of the corner may be missing",
            corner + 1
        ),
        _ => return None,
    };
    Some(Said::Note(Note { text, at: Vec::new() }))
}
