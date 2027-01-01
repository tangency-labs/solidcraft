//! The metal a floating fillet's deep penetration (s) fuses past its corner, where the parts would be (W865):
//! the root drawn on parts ([`FusedRoot`](super::FusedRoot)), along the path and round its corners as the bead goes
//! (W970), in one with the bead.
//!
//! shortcut: where no root runs along all of the path (a bend tighter than it is deep) each piece's ends square at
//! the corners, and the user is told; upgrade when a path with such a bend and corners is asked for.

use solidcraft_kernel::api::{Region2, Vec3};
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{Body, Contour, PathSeg};

use super::{Result, WeldNotice, arr, dot, over_roots, root_region, vunit};
use crate::weld::WeldSettings;
use crate::weld_fillet::FilletFace;
use crate::weld_float::{FloatRun, FloatSection, closes, exact_path, path_length, station, sub_path, toes_of, up_at};

/// The cosine of the turn (1 degree) up to which a piece of the path runs on into the next.
const RUNS_ON: f64 = 0.999_847_695_156_391_2;

/// The fillet's face `face` as its section was filled.
pub(super) fn face_of(face: Contour) -> FilletFace {
    match face {
        Contour::Convex { height } => FilletFace::Convex { height },
        Contour::Concave { depth } => FilletFace::Concave { depth },
        _ => FilletFace::Flat,
    }
}

/// The section of the root past the corner of the fillet `section`; the notice where its penetration has none.
/// `None` for another weld, and without a penetration.
pub(super) fn of(s: &WeldSettings, section: &FloatSection, face: FilletFace) -> Option<std::result::Result<Region2, WeldNotice>> {
    let &deep = s.size.get("s")?;
    Some(root_region(toes_of(section)?, face, deep))
}

/// `beads` laid along `part`, its section's up `up` where it starts, the `root` in one with them: round the corners
/// as they go, with a point at the `mitres`. A root stops a leg short of tapered or rounded `ends`, as on parts.
pub(super) fn under(
    beads: Vec<Body>,
    (part, up, ends): (&[PathSeg], [f64; 3], [End; 2]),
    section: &FloatSection,
    root: &Region2,
    mitres: &[Vec3],
    notices: &mut Vec<WeldNotice>,
) -> Result<Vec<Body>> {
    let mut tell = |notice: WeldNotice| {
        if !notices.contains(&notice) {
            notices.push(notice);
        }
    };
    let whole = exact_path(part)?;
    let length = path_length(&whole)?;
    let FloatSection::Fillet { legs, .. } = section else { return Ok(beads) };
    // (a path that closes has no ends to shape)
    let ends = if closes(&whole)? { [End::Square; 2] } else { ends };
    let back = ends.map(|end| if end == End::Square { 0.0 } else { legs[0].max(legs[1]) });
    let (from, to) = (back[0], length - back[1]);
    if !(to - from > 0.1) {
        tell(WeldNotice::PenetrationNotDrawn);
        return Ok(beads);
    }
    let pieces = if ends == [End::Square; 2] { whole.clone() } else { sub_path(&whole, [from, to])? };
    if pieces.len() > 1 {
        let run = FloatRun::of(&pieces, up_at(&whole, up, from, true)?, section, root, [End::Square; 2]);
        if let Ok(roots) = run.and_then(|run| run.mitred(mitres).pass(root)) {
            return Ok(over_roots(beads, roots));
        }
    }
    let (mut roots, mut at) = (Vec::new(), from);
    let mut before: Option<[f64; 3]> = None;
    for piece in pieces.chunks(1) {
        let long = path_length(piece)?;
        let way = |s: f64| station(piece, s).ok().and_then(|(_, along)| vunit(arr(along)));
        if before.zip(way(0.0)).is_some_and(|(a, b)| dot(a, b) < RUNS_ON) {
            tell(WeldNotice::PenetrationNotAtCorners);
        }
        before = way(long);
        let standing = up_at(&whole, up, at, true)?;
        // (a bend tighter than the root is deep carries none)
        match FloatRun::of(piece, standing, section, root, [End::Square; 2]).and_then(|run| run.pass(root)) {
            Ok(made) => roots.extend(made),
            Err(_) => tell(WeldNotice::PenetrationNotDrawn),
        }
        at += long;
    }
    Ok(over_roots(beads, roots))
}
