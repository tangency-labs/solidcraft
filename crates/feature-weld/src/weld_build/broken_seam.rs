//! Butt seams a plate's outline breaks off or interrupts: a corner rounded at the seam's end (laser cut
//! sheet, B35-7), and a hole or a notch through a plate at the seam, where the run stops and starts again
//! after it (B35-2, B46-8).

use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, FillOptions};

use super::{
    BuiltWeld, DoubleGroove, GroovePick, NoGroove, Picked, Result, Stretch, TOUCH, WeldBuildRefusal, WeldNote, WeldNotice, WeldSettings, arr,
    butt_lengths, dot, faces_beside, vsub, vunit, wall_pieces,
};
use crate::weld_groove::{interrupted, rounds_outline};

/// Whether face `f` of plate `body`, `sides` its two large sides, is a rounding of its outline beside a
/// flat wall in the gap (`in_gap`): it ends that wall and is none of the groove.
pub(super) fn ends_a_wall(body: &Body, f: usize, sides: &[usize], in_gap: &dyn Fn(usize) -> bool) -> bool {
    let square = |s: usize| body.face_plane_normal(s).ok().flatten().is_some_and(|n| rounds_outline(body, f, n.value));
    sides.iter().any(|&s| square(s))
        && faces_beside(body, &[f]).into_iter().any(|g| !sides.contains(&g) && in_gap(g) && body.planar_face(g).is_some())
}

/// The faces of the notches in the long edges of the groove walls `walls` of `body` (its floor, its ends), `edges` the
/// body's edges: those that meet the wall only between two of its edges on one line, and no higher than these. A corner cut out
/// at the end of such an edge has its floor past that end, shorter than the edge: the same way round, a plate that is thicker over
/// half the wall at most has no notch.
pub(super) fn notch_faces(body: &Body, edges: &[(Vec<u32>, Vec<Vec3>)], walls: &[usize]) -> Vec<usize> {
    let mut found: Vec<usize> = Vec::new();
    for &wall in walls {
        // the wall's edges, each with the face across it
        let across = |faces: &[u32]| faces.iter().map(|&f| f as usize).find(|&f| f != wall);
        let of_wall = edges.iter().filter(|(faces, _)| faces.iter().any(|&f| f as usize == wall));
        let rim: Vec<(usize, &[Vec3])> = of_wall.filter_map(|(faces, points)| Some((across(faces)?, points.as_slice()))).collect();
        // (a round wall, a U's, runs on smoothly from the straight one over it, whose normal is no level)
        let round = body.planar_face(wall).is_none();
        for &(side, points) in &rim {
            let (Some(p), Some(q)) = (points.first(), points.last()) else { continue };
            let Some(out) = body.face_plane_normal(side).ok().flatten().map(|n| n.value) else { continue };
            for (start, end) in [(arr(*p), arr(*q)), (arr(*q), arr(*p))] {
                let Some(way) = vunit(vsub(end, start)) else { continue };
                let past = |at: &Vec3| dot(vsub(arr(*at), end), way);
                let on_line = |at: &Vec3| {
                    let off = vsub(arr(*at), end);
                    dot(off, off) - past(at) * past(at) <= TOUCH * TOUCH
                };
                // where the next edge on this one's line starts past its end
                let on = rim.iter().filter(|(_, points)| points.iter().all(on_line));
                let starts = on.filter_map(|(_, points)| points.iter().map(past).reduce(f64::min));
                let cut_out = || {
                    let same_way = |f: usize| body.face_plane_normal(f).ok().flatten().is_some_and(|n| dot(n.value, out) > 0.999);
                    let floor = |points: &[Vec3]| points.iter().all(|at| past(at) >= -TOUCH && dot(vsub(arr(*at), end), out) < -TOUCH);
                    let floors = rim.iter().filter(|(f, points)| *f != side && floor(points) && same_way(*f));
                    let far = floors.flat_map(|(_, points)| points.iter().map(past)).reduce(f64::max)?;
                    (far < dot(vsub(end, start), way)).then_some(far)
                };
                let Some(next) = starts.filter(|t| *t > TOUCH).reduce(f64::min).or_else(cut_out) else { continue };
                let no_higher = |at: &Vec3| round || dot(vsub(arr(*at), end), out) <= TOUCH;
                let between = |at: &Vec3| past(at) >= -TOUCH && past(at) <= next + TOUCH && no_higher(at);
                let inside = |f: usize| rim.iter().filter(|(g, _)| *g == f).all(|(_, points)| points.iter().all(between));
                found.extend(rim.iter().map(|(f, _)| *f).filter(|&f| inside(f)));
            }
        }
    }
    found
}

/// The groove faces of `pick` with the other pieces a hole or a notch cuts its walls in
/// ([`wall_pieces`]), those joined to its outer face alone: not the next lip's end in the same plane.
/// `None` where no wall is in pieces.
fn pieces(pick: &GroovePick<'_>) -> Option<Vec<usize>> {
    let body = pick.part;
    let all = wall_pieces(body, pick.faces, pick.outer);
    let mut kept = pick.faces.to_vec();
    let mut beside = faces_beside(body, &[pick.outer]);
    loop {
        let more: Vec<usize> = all.iter().copied().filter(|f| !kept.contains(f) && beside.contains(f)).collect();
        if more.is_empty() {
            break;
        }
        beside = faces_beside(body, &more);
        kept.extend(more);
    }
    let in_line = |f: usize| wall_pieces(body, &[f], pick.outer).into_iter().any(|g| g != f && kept.contains(&g));
    kept.iter().any(|&f| in_line(f)).then_some(kept)
}

/// The butt weld `s` on every stretch a hole or a notch leaves of the seam between plates `picks`, each
/// with the groove's one section, or its lengths on them. `None` where nothing interrupts the seam.
pub(super) fn laid(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    pair: [usize; 2],
    [left, right]: [&GroovePick<'_>; 2],
    options: &FillOptions,
    double: DoubleGroove,
    unmarked: &dyn Fn(Box<NoGroove>) -> Result<BuiltWeld>,
    strip: Option<&Picked>,
) -> Option<Result<BuiltWeld>> {
    let (a, b) = (pieces(left), pieces(right));
    let notched = |pick: &GroovePick<'_>| !notch_faces(pick.part, &pick.part.edge_faces_and_points(), pick.faces).is_empty();
    if a.is_none() && b.is_none() && !notched(left) && !notched(right) {
        return None;
    }
    let left = GroovePick { faces: a.as_deref().unwrap_or(left.faces), ..*left };
    let right = GroovePick { faces: b.as_deref().unwrap_or(right.faces), ..*right };
    let picks = [&left, &right];
    // (a joint that does not read so is refused or built as its own faces say)
    let open = interrupted(picks).ok()??;
    Some(butt_lengths(s, parts, pair, picks, options, double, unmarked, Some(&open), strip))
}

/// What of the lengths `asked` lies on the stretches `open`.
pub(super) fn on_stretches(asked: &[Stretch], open: &[Stretch]) -> Vec<Stretch> {
    let shared = |a: &Stretch, o: &Stretch| Stretch { from: a.from.max(o.from), to: a.to.min(o.to) };
    asked.iter().flat_map(|a| open.iter().map(move |o| shared(a, o))).filter(|s| s.to - s.from > TOUCH).collect()
}

/// What the user, the weld list and the symbol are told where the lengths `asked` are laid as `laid`: nothing where the
/// hole or the notch takes none of them.
///
/// # Errors
/// [`WeldBuildRefusal::Picks`] where it takes them all.
pub(super) fn told(asked: &[Stretch], laid: &[Stretch]) -> Result<Vec<WeldNotice>> {
    if laid.is_empty() && !asked.is_empty() {
        return Err(WeldBuildRefusal::Picks(super::seam_openings::ALL_OPEN));
    }
    let sum = |lengths: &[Stretch]| lengths.iter().map(|s| s.to - s.from).sum::<f64>();
    let (whole, length) = (sum(asked), sum(laid));
    if whole - length <= TOUCH {
        return Ok(Vec::new());
    }
    let beads = match laid.len() {
        1 => "1 bead".to_owned(),
        n => format!("{n} beads"),
    };
    let text = format!("a hole or a notch interrupts the seam: the weld stops at it and starts again after it, {beads}, {length:.2} mm in all");
    Ok(vec![WeldNotice::Groove(WeldNote { text, warning: false }), WeldNotice::BeadsLaid { beads: laid.len(), length }])
}
