//! How flat the two plates of a butt joint lie to each other (W30): off by no more than the weld tolerance they
//! are built as level ones, past it on the plates as they lie, and the user is told.

use solidcraft_kernel::affine;

use super::{GroovePick, Result, WeldNote, edge_middle, point, toe_edge};
use crate::weld::WeldSettings;
use crate::weld_tolerance::{Deviation, Family, Joint, Level, Sizes, tolerance};

/// Parts this many degrees off each other still lie parallel (ISO/TR 25901-1:2016 2.1.4.7, a lap joint: "0° to 5°");
/// plates meeting at more are drawn at an angle, and are not told that they are off flat.
const PARALLEL: f64 = 5.0;

/// How the two sides of a butt joint lie to each other.
struct OffFlat {
    /// How far off flat, across the joint, in degrees.
    degrees: f64,
    /// How far the narrower of the two reaches from the joint (mm): the shorter leg of the angle, by which
    /// ISO 13920 gives its tolerance.
    leg: f64,
}

/// How the outer faces of `picks` lie to each other, seen along the first one's toe: plates that taper along
/// the joint are level across it. `None` for a T joint's through part and for a side that is no plane.
///
/// # Errors
/// The errors of the kernel calls.
fn read(picks: [&GroovePick<'_>; 2]) -> Result<Option<OffFlat>> {
    let (mut ups, mut leg, mut run) = ([[0.0; 3]; 2], f64::INFINITY, None);
    for (pick, up) in picks.into_iter().zip(&mut ups) {
        if pick.faces.contains(&pick.outer) {
            return Ok(None);
        }
        let (Some(n), Some(toe)) = (pick.part.face_plane_normal(pick.outer)?, toe_edge(pick, pick.faces)?) else { return Ok(None) };
        *up = n.value;
        let ends = |e: usize| -> Vec<[f64; 3]> {
            let vertices = pick.part.topology().edge_vertices(e);
            vertices.into_iter().flatten().filter_map(|v| pick.part.vertex_point(v as usize)).map(point).collect()
        };
        if let (None, [p, q]) = (run, ends(toe).as_slice()) {
            run = affine::directed_unit([q[0] - p[0], q[1] - p[1], q[2] - p[2]]);
        }
        // shortcut: read at the face's corners; a side that bulges out between two of them reaches farther
        let (at, inward) = (edge_middle(pick.part, toe)?, pick.part.edge_inward(toe, pick.outer)?);
        let corners = pick.part.rim_edges(&[pick.outer])?.into_iter().flat_map(ends);
        leg = leg.min(corners.map(|p| affine::distance_along(at, inward, p)).fold(0.0, f64::max));
    }
    let Some(run) = run else { return Ok(None) };
    let [Ok([_, a]), Ok([_, b])] = ups.map(|up| affine::frame_axes(run, up)) else { return Ok(None) };
    Ok(Some(OffFlat { degrees: solidcraft_kernel::angle_between_deg(a, b), leg }))
}

/// How many degrees off flat butt plates may lie and be built as level ones, the narrower reaching `leg` from the
/// joint (400 mm or less where not given).
pub(super) fn silent(leg: Option<f64>) -> f64 {
    let sizes = Sizes { l: leg, ..Sizes::default() };
    tolerance(Family::Iso, Joint::Butt, Deviation::Tilt, sizes, Level::C).map_or(0.0, |band| band.silent)
}

/// Whether the plates of `picks` lie flat to each other within their weld tolerance.
/// shortcut: the standard's, not the user's own, which only says when the weld tells; pass the settings in if
/// someone sets a wider one and misses a root gap, say, on such plates.
///
/// # Errors
/// As [`read`].
pub(super) fn as_level(picks: [&GroovePick<'_>; 2]) -> Result<bool> {
    Ok(read(picks)?.is_some_and(|off| off.degrees <= silent(Some(off.leg))))
}

/// What the butt weld `s` between the plates `picks` tells of plates a little off flat, past its tolerance.
pub(crate) fn off_flat_note(s: &WeldSettings, picks: [&GroovePick<'_>; 2]) -> Option<WeldNote> {
    let OffFlat { degrees, leg } = read(picks).ok()??;
    // (a beam weld's quality standard has a row of its own for a butt joint's angle)
    let beam = Family::of(&s.symbol_standard) == Family::Iso && s.quality.as_deref().is_some_and(|q| q.starts_with("ISO 13919-1-"));
    let joint = if beam { Joint::Fusion } else { Joint::Butt };
    let sizes = Sizes { l: Some(leg), ..Sizes::default() };
    let band = s.tolerance(joint, Deviation::Tilt, sizes, crate::weld_build::level(s))?;
    // (half of the last figure told: never "0.75° past 0.75°")
    if degrees <= band.silent + 0.005 || degrees > PARALLEL {
        return None;
    }
    let limit = if band.user { format!("the {:.2}° set for this weld", band.silent) } else { format!("{}, {:.2}°", band.source, band.silent) };
    let text = format!("the plates lie {degrees:.2}° off flat to each other, past {limit}: the weld joins them as they lie");
    Some(WeldNote { text, warning: false })
}
