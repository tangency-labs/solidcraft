//! A groove cut from both faces of a plate whose edge between its two sides is out of level with the plate's faces:
//! plates that taper in thickness, a tip a hundredth off in an imported plate. The levels its two ends lie at tell
//! no side of it apart ([`super::plate_levels`]), so each flat groove face is read against the edge beside it, at
//! the same place along the joint (row w619).

use super::{PlateRead, SQUARE_FACE, TOUCH, Up, dot, run_length, vsub};

/// How far off a level or a face a point still counts as on it (mm), as [`super::plate_levels`] has it.
const LEVEL: f64 = 0.01;

/// `levels` (the faces of a plate's groove that open up, its root faces, the ones that open down) with the root
/// faces that open to one side of the edge they start at ([`opens_up`]) put with that side. As they are where the
/// plate is not cut from both its faces then.
pub(super) fn sorted(read: &PlateRead, up: Up, levels: [Vec<usize>; 3]) -> [Vec<usize>; 3] {
    let [mut top, mut root, mut bottom] = levels.clone();
    root.retain(|&f| match opens_up(read, f, up) {
        Some(true) => {
            top.push(f);
            false
        }
        Some(false) => {
            bottom.push(f);
            false
        }
        None => true,
    });
    if top.is_empty() || bottom.is_empty() { levels } else { [top, root, bottom] }
}

/// Whether the flat groove face `f` of a straight joint opens up along `up` from its edge at the root (the one it
/// shares with another groove face, or that touches the other plate), or down. `None` where it has no such edge,
/// lies on both sides of it, or does not open: all of it as near the other plate as that edge, or square to its plate. (A
/// root face that reaches past the other plate's underside is farther off below only because nothing is across from it.)
fn opens_up(read: &PlateRead, f: usize, up: Up) -> Option<bool> {
    let (_, n, on) = read.flat.iter().find(|(g, ..)| *g == f)?;
    if !matches!(up, Up::Along(_)) || up.facing(*n, *on).abs() < SQUARE_FACE {
        return None;
    }
    let (_, points) = read.gap.iter().find(|(g, _)| *g == f)?;
    let shared = |p: [f64; 3]| read.gap.iter().filter(|(g, _)| *g != f).flat_map(|(_, pts)| pts).any(|(q, _)| run_length([p, *q]) <= TOUCH);
    let (edge, rest): (Vec<([f64; 3], f64)>, Vec<([f64; 3], f64)>) = points.iter().copied().partition(|(p, d)| *d <= TOUCH || shared(*p));
    let from = *edge.first()?;
    let to = edge.into_iter().max_by(|a, b| run_length([from.0, a.0]).total_cmp(&run_length([from.0, b.0])))?;
    let along = vsub(to.0, from.0);
    if run_length([from.0, to.0]) <= TOUCH {
        return None;
    }
    // how far each of its other points lies above the edge, and how much farther from the other plate, there
    let off: Vec<(f64, f64)> = rest
        .iter()
        .map(|(p, d)| {
            let k = dot(vsub(*p, from.0), along) / dot(along, along);
            let there = |a: f64, b: f64| a + (b - a) * k;
            (up.level(*p) - there(up.level(from.0), up.level(to.0)), d - there(from.1, to.1))
        })
        .collect();
    if !off.iter().any(|(_, back)| *back > TOUCH) {
        return None;
    }
    match (off.iter().all(|(above, _)| *above > LEVEL), off.iter().all(|(above, _)| *above < -LEVEL)) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

/// Whether the point `q` clicked lies on one of the flat groove faces `faces` of a plate, and on no other one.
pub(super) fn lies_on(read: &PlateRead, faces: &[usize], up: Up, q: [f64; 3]) -> bool {
    let highest = |f: usize| {
        let of_face = read.gap.iter().filter(|(g, _)| *g == f).flat_map(|(_, pts)| pts);
        of_face.map(|(p, _)| up.level(*p)).fold(f64::NEG_INFINITY, f64::max)
    };
    let on = |f: usize, n: [f64; 3], p: [f64; 3]| dot(vsub(q, p), n).abs() < LEVEL && up.level(q) <= highest(f) + LEVEL;
    let clicked: Vec<usize> = read.flat.iter().filter(|(f, n, p)| on(*f, *n, *p)).map(|(f, ..)| *f).collect();
    !clicked.is_empty() && clicked.iter().all(|f| faces.contains(f))
}
