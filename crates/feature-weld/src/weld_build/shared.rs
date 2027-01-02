//! Metal that two welds would both lay (Q3, B42-4): where welds of their own meet in a corner or cross each
//! other, the later one is laid against the earlier one, as it is welded.

use std::collections::BTreeMap;

use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, BoolOp};

use crate::weld_fillet::{LaidJoint, corner_between};

use super::run_into::{length, middle_of, off_line, rejoined, split_by_flats};
use super::{TOUCH, arr, boxes_cross, clear::clear, distance, out_of_parts, unlike_corner, vadd, vsub, vunit};

/// What the welds laid before it leave of a weld ([`less_shared`]).
#[derive(Clone, Default)]
pub struct LessShared {
    /// Its beads in their order, `None` for one that lies wholly in the earlier ones; `None` for all where they share
    /// nothing: beads that only touch stay the solids they are.
    pub left: Option<Vec<Option<Body>>>,
    /// How many times a bead could not be cut at an earlier one it meets: it stays whole there.
    pub refused: usize,
    /// How many corners it turns at its own size, where the weld it meets there has another: a step stands there.
    pub steps: usize,
    /// How many corners between its end and another weld's stay bare.
    pub bare: usize,
    /// How much of its metal (mm³) is left to each of the earlier beads, in their order; what two of them lay is the
    /// first one's.
    pub taken: Vec<f64>,
}

/// The kernel cuts a bead at another one neither way.
struct Uncut;

/// `beads`, those of one weld in their order, each less what it shares with `earlier`, the beads of welds laid
/// before it.
pub fn less_shared(beads: &[Body], earlier: &[Body]) -> LessShared {
    let _span = solidcraft_profile::span("weld", "less_shared");
    let (mut shares, mut refused) = (false, 0);
    let mut left = Vec::with_capacity(beads.len());
    let mut taken = vec![0.0; earlier.len()];
    let volume = |body: &Body| body.volume_at(1e-9).unwrap_or(0.0);
    for bead in beads {
        let mut rest = Some(bead.clone());
        for (other, taken) in earlier.iter().zip(&mut taken) {
            let Some(now) = &rest else { break };
            match less(now, other) {
                Ok(Some(cut)) => {
                    shares = true;
                    *taken += volume(now) - cut.as_ref().map_or(0.0, volume);
                    rest = cut;
                }
                Ok(None) => {}
                Err(Uncut) => refused += 1,
            }
        }
        left.push(rest);
    }
    LessShared { left: shares.then_some(left), refused, steps: 0, bare: 0, taken }
}

/// Run `drawn`, the beads `whole` of a weld as they are drawn so far, on round the outside corners of a part where they
/// end at `other`, the beads of a weld laid before it (Q3): with what `both`, the picks of the two built as one weld of
/// its settings, lays beyond them and beyond `beside`, the runs of both alone at its settings where the beads are not
/// these: those pieces. None where they meet at no such corner, or the kernel does not part it from the runs.
pub fn round_corner(whole: &[Body], drawn: &mut [Body], other: &[Body], beside: &[Body], both: &[Body]) -> Vec<Body> {
    let _span = solidcraft_profile::span("weld", "round_corner");
    let laid: Vec<Body> = [whole, beside, other].concat();
    let corners = less_shared(both, &laid);
    if corners.refused > 0 {
        return Vec::new();
    }
    let pieces = corners.left.into_iter().flatten().flatten().flat_map(|rest| rest.lumps().unwrap_or_default());
    join_corners(pieces.collect(), drawn, other)
}

/// Run `drawn`, the beads of a weld, on round the corners to `other`, the beads of one of another size, between any of `mine` and
/// `theirs`, the joints the two were laid along ([`crate::weld_fillet::joints_laid`]), that end at one; kept out of `parts`, as the
/// beads are. The larger one goes round and comes down to the smaller one behind the corner ([`unlike_corner`], W246); where it
/// does not, the corner grows from the one size to the other (AlexanderMech, 24 Dec). The pieces laid; none where the kernel
/// builds none, or one that does not end as the beads do (a root under them, toes run out, a leg that follows an edge, the joint
/// of a bead of another size that was dropped).
pub fn smooth_corners(drawn: &mut [Body], other: &[Body], mine: &[LaidJoint], theirs: &[LaidJoint], parts: &[(&str, &Body)]) -> Vec<Body> {
    let _span = solidcraft_profile::span("weld", "smooth_corners");
    let mut turned = Vec::new();
    for a in theirs {
        for b in mine {
            let Some(piece) = corner_between(a, b) else { continue };
            // (against the beads as they are by now: a joint noted twice finds its end taken)
            let ends = |beads: &[Body]| beads.iter().any(|bead| end_to_end(bead, &piece));
            if ends(other) && ends(drawn) {
                if let Some(pieces) = larger_round(drawn, other, [b, a], &piece, parts) {
                    turned.extend(pieces);
                    continue;
                }
                turned.extend(join_corners(out_of_parts(vec![piece], parts).0, drawn, other));
            }
        }
    }
    turned
}

/// Run the bead of `drawn` that ends at the corner `grows` fills, the one between the joints `mine` and `theirs`, round it to `other` with the
/// larger of the two ([`unlike_corner::round`]), all of it or nothing.
fn larger_round(drawn: &mut [Body], other: &[Body], [mine, theirs]: [&LaidJoint; 2], grows: &Body, parts: &[(&str, &Body)]) -> Option<Vec<Body>> {
    let round = unlike_corner::round(theirs, mine, [other, drawn])?;
    let bead = drawn.iter_mut().find(|bead| end_to_end(bead, grows))?;
    let volume = |body: &Body| body.volume_at(1e-9);
    let pieces = out_of_parts(vec![round.piece(false)?], parts).0;
    let more = pieces.iter().map(volume).sum::<Option<f64>>()?;
    // (beside the smaller bead it lies on that one's face as far as a line, which the kernel does not always join; its whole section does)
    let whole = || out_of_parts(round.piece(true).into_iter().collect(), parts).0;
    let onto = |pieces: &[Body]| {
        let one = pieces.iter().try_fold(bead.clone(), |one, piece| joined(&one, piece))?;
        ((volume(&one)? - volume(bead)? - more).abs() < 1e-3).then_some(one)
    };
    *bead = (!pieces.is_empty()).then(|| onto(&pieces).or_else(|| onto(&whole())))??;
    Some(pieces)
}

/// Whether a face of `a` and one of `b` are the same all over, as the flat ends of two beads that run on into each other.
fn end_to_end(a: &Body, b: &Body) -> bool {
    let rims = |body: &Body| {
        let mut rims: BTreeMap<usize, Vec<Vec3>> = BTreeMap::new();
        for (faces, points) in body.edge_faces_and_points() {
            for face in faces {
                rims.entry(face as usize).or_default().extend(points.iter().copied());
            }
        }
        rims
    };
    let on = |body: &Body, face: usize, rim: &[Vec3]| {
        !rim.is_empty() && rim.iter().all(|p| body.point_lies_on_face(face, *p, TOUCH).is_ok_and(|on| on.is_some()))
    };
    let (mine, theirs) = (rims(a), rims(b));
    mine.iter().any(|(f, own)| theirs.iter().any(|(g, rim)| on(b, *g, own) && on(a, *f, rim)))
}

/// Those of `pieces` that run from `other` to one of `drawn`, each made one with that.
fn join_corners(pieces: Vec<Body>, drawn: &mut [Body], other: &[Body]) -> Vec<Body> {
    let mut turned = Vec::new();
    for piece in pieces {
        // (a skin between two solids of one shape is no corner, nor what does not run from the one weld to the other)
        if !boxes_cross(&piece, &piece) || !other.iter().any(|bead| joined(bead, &piece).is_some()) {
            continue;
        }
        if let Some((k, one)) = drawn.iter().enumerate().find_map(|(k, bead)| Some((k, joined(bead, &piece)?))) {
            drawn[k] = one;
            turned.push(piece);
        }
    }
    turned
}

/// Where a bead of `own` and one of `other` end at one outside corner, nothing laid between them: the middle of the edge
/// their two ends share there. Not where the two share metal or lie face to face, one running on from the other.
pub fn end_corners(own: &[Body], other: &[Body]) -> Vec<[f64; 3]> {
    let theirs: Vec<(&Body, Vec<[[f64; 3]; 2]>)> = other.iter().map(|bead| (bead, end_edges(bead))).collect();
    let mut found: Vec<[f64; 3]> = Vec::new();
    for bead in own {
        let mine = end_edges(bead);
        for (other, theirs) in &theirs {
            let shared: Vec<[f64; 3]> = mine.iter().flat_map(|a| theirs.iter().filter_map(|b| one_line(a, b))).collect();
            if shared.is_empty() || !matches!(less(bead, other), Ok(None)) || joined(bead, other).is_some() {
                continue;
            }
            for at in shared {
                if !found.iter().any(|known| length(vsub(*known, at)) <= TOUCH) {
                    found.push(at);
                }
            }
        }
    }
    found
}

/// How many of `ends` ([`end_corners`]) none of the `pieces` laid at corners fills.
pub fn still_bare(ends: &[[f64; 3]], pieces: &[Body]) -> usize {
    ends.iter().filter(|at| !pieces.iter().any(|piece| distance(piece, **at) <= TOUCH)).count()
}

/// The straight edges of `bead` but those along its run: the ones round its ends. Its run is the way most of them go, of
/// two ways the one with the longest: each corner of the section has an edge along it, a side only one at each end. (Not
/// the longest alone: under a crowned face on a short run those are the legs.)
fn end_edges(bead: &Body) -> Vec<[[f64; 3]; 2]> {
    let lines = bead.edge_faces_and_points().into_iter().filter_map(|(_, points)| match points[..] {
        [a, b] => Some([arr(a), arr(b)]),
        _ => None,
    });
    let long = |line: &[[f64; 3]; 2]| length(vsub(line[1], line[0]));
    let lines: Vec<[[f64; 3]; 2]> = lines.filter(|line| long(line) >= TOUCH).collect();
    let one_way = |a: &[[f64; 3]; 2], b: &[[f64; 3]; 2]| {
        let ways = vunit(vsub(a[1], a[0])).zip(vunit(vsub(b[1], b[0])));
        ways.is_some_and(|(a, b)| length(vsub(a, b)).min(length(vadd(a, b))) < 1e-3)
    };
    let along = |line: &[[f64; 3]; 2]| lines.iter().filter(|other| one_way(line, other)).count();
    let Some(run) = lines.iter().max_by(|a, b| along(a).cmp(&along(b)).then(long(a).total_cmp(&long(b)))) else { return Vec::new() };
    lines.iter().filter(|line| !one_way(run, line)).copied().collect()
}

/// The middle of the shorter of two edges that lies on the other all along.
fn one_line(a: &[[f64; 3]; 2], b: &[[f64; 3]; 2]) -> Option<[f64; 3]> {
    let long = |line: &[[f64; 3]; 2]| length(vsub(line[1], line[0]));
    let (short, line) = if long(a) <= long(b) { (a, b) } else { (b, a) };
    short.iter().all(|p| off_line(*p, line) <= TOUCH).then(|| middle_of(short))
}

/// `a` and `b` as one body, where they lie face to face.
fn joined(a: &Body, b: &Body) -> Option<Body> {
    solidcraft_kernel::boolean(a, b, BoolOp::Union).ok().flatten().filter(|one| one.material_region_count() == 1)
}

/// What is left of `bead` outside `other`, nothing where it lies wholly in it; `Ok(None)` where they share nothing.
fn less(bead: &Body, other: &Body) -> Result<Option<Option<Body>>, Uncut> {
    if !boxes_cross(bead, other) || clear(bead, other) {
        return Ok(None);
    }
    let Ok(shared) = solidcraft_kernel::boolean(bead, other, BoolOp::Intersect) else { return less_by_flats(bead, other) };
    // (faces that lie on each other may come back as a skin: that is touching)
    let Some(shared) = shared.filter(|shared| boxes_cross(shared, shared)) else { return Ok(None) };
    if let Ok(rest) = solidcraft_kernel::boolean(bead, other, BoolOp::Cut)
        && adds_up(bead, rest.as_ref(), shared.volume_at(1e-9))
    {
        return Ok(Some(rest));
    }
    // (they do share metal: finding none of it is no answer)
    less_by_flats(bead, other)?.map(Some).ok_or(Uncut)
}

/// [`less`] along the planes of `other`'s flat faces, where the kernel refuses the plain cut or gets it wrong.
fn less_by_flats(bead: &Body, other: &Body) -> Result<Option<Option<Body>>, Uncut> {
    let [outside, inside] = split_by_flats(bead, other).ok_or(Uncut)?;
    if inside.is_empty() {
        return Ok(None);
    }
    let mut rest: Option<Body> = None;
    for piece in rejoined(outside) {
        rest = Some(match rest {
            None => piece,
            Some(one) => solidcraft_kernel::boolean(&one, &piece, BoolOp::Union).ok().flatten().ok_or(Uncut)?,
        });
    }
    let shared = inside.iter().map(|b| b.volume_at(1e-9)).sum::<Option<f64>>();
    if adds_up(bead, rest.as_ref(), shared) { Ok(Some(rest)) } else { Err(Uncut) }
}

/// Whether what is gone of `bead`, where `rest` is left, is what it shared. (A boolean may come back without one of its
/// pieces, K360.)
fn adds_up(bead: &Body, rest: Option<&Body>, shared: Option<f64>) -> bool {
    let is = rest.map_or(Some(0.0), |rest| rest.volume_at(1e-9));
    let (Some(whole), Some(is), Some(shared)) = (bead.volume_at(1e-9), is, shared) else { return false };
    (whole - is - shared).abs() < 0.5 * shared
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weld_motion_tests::block;
    use solidcraft_kernel::profiles::{ProfileCurve, extrude_curves};

    /// The legs of a flat fillet a5: 25 mm2.
    const L: f64 = 5.0 * std::f64::consts::SQRT_2;

    /// A flat fillet a5 in the corner of the coordinate planes, `long` from the origin along axis `k`.
    fn run(k: usize, long: f64) -> Body {
        let on = |axis: usize, by: f64| std::array::from_fn(|i| if i == axis % 3 { by } else { 0.0 });
        let corners: [[f64; 3]; 3] = [[0.0; 3], on(k + 1, L), on(k + 2, L)];
        let outline: Vec<_> = (0..3).map(|i| ProfileCurve::Line { start: corners[i], end: corners[(i + 1) % 3] }).collect();
        extrude_curves(&outline, on(k, 1.0), long, true).unwrap()
    }

    fn is(what: &str, left: Option<&Body>, want: f64) {
        let volume = left.map_or(0.0, |b| b.volume_at(1e-9).unwrap());
        assert!((volume - want).abs() < 1e-3, "{what}: {volume}, by hand {want}");
    }

    /// B42-4a: two runs along the floor, 100 long, and one up the corner, 80 long, 25 mm2 each. Two of them share
    /// the integral of (L - t)^2 from 0 to L, L^3 / 3 = 117.85; all three L^3 / 4 = 88.39.
    #[test]
    fn beads_that_meet_in_a_corner_share_no_metal_w591() {
        let (two, three) = (L * L * L / 3.0, L * L * L / 4.0);
        let runs = [run(0, 100.0), run(1, 100.0), run(2, 80.0)];
        let second = less_shared(&runs[1..2], &runs[..1]).left.unwrap();
        is("the second", second[0].as_ref(), 2500.0 - two);
        let third = less_shared(&runs[2..], &runs[..2]).left.unwrap();
        is("the third", third[0].as_ref(), 2000.0 - (2.0 * two - three));
    }

    /// A fillet of 120 along x on a floor at z 0. A butt weld's cap 11.2 wide and 2 high runs under it, up to the web:
    /// they share 11.2 (2 L - 2) = 135.99. Its flush bead 1 wide under the floor, and a run on from the fillet's end,
    /// only touch it. A tack inside the bead is gone.
    #[test]
    fn a_bead_across_another_loses_what_they_share_and_one_beside_it_nothing_w591() {
        let fillet = run(0, 120.0);
        let cap = block([54.4, 0.0, 0.0], [65.6, 40.0, 2.0]);
        let left = less_shared(std::slice::from_ref(&fillet), std::slice::from_ref(&cap)).left.unwrap();
        is("the fillet over the cap", left[0].as_ref(), 3000.0 - 11.2 * (2.0 * L - 2.0));
        let left = less_shared(&[cap], std::slice::from_ref(&fillet)).left.unwrap();
        is("the cap under the fillet", left[0].as_ref(), 11.2 * 80.0 - 11.2 * (2.0 * L - 2.0));

        let beside = [block([59.5, 0.0, -10.0], [60.5, 40.0, 0.0]), block([120.0, 0.0, 0.0], [160.0, L, L])];
        let touching = less_shared(std::slice::from_ref(&fillet), &beside);
        assert!(touching.left.is_none() && touching.refused == 0, "they only touch");
        let tack = block([10.0, 0.5, 0.5], [20.0, 1.5, 1.5]);
        assert!(matches!(less_shared(&[tack], &[fillet]).left.as_deref(), Some([None])));
    }

    /// Two runs 2 x 2, each 10 long, that end at the corner (10, 0): built as one they fill the 2 x 2 x 2 beyond both,
    /// 8 mm3, which goes to the one that turns, 40 + 8. Built as the two runs alone they turn nothing.
    #[test]
    fn a_run_that_ends_at_another_s_corner_takes_what_lies_between_w622() {
        let (own, other) = (block([0.0, -2.0, 0.0], [10.0, 0.0, 2.0]), block([10.0, 0.0, 0.0], [12.0, 10.0, 2.0]));
        let both = joined(&block([0.0, -2.0, 0.0], [12.0, 0.0, 2.0]), &other).unwrap();
        let mut drawn = [own.clone()];
        let [own_, other_] = [&own, &other].map(std::slice::from_ref);
        assert!(round_corner(own_, &mut drawn, other_, &[], &[own.clone(), other.clone()]).is_empty());
        is("two runs", drawn.first(), 40.0);
        let pieces = round_corner(own_, &mut drawn, other_, &[], &[both]);
        is("run round", drawn.first(), 48.0);

        // their ends share the upright edge at (10, 0), 2 high: bare until the piece is there
        let ends = end_corners(own_, other_);
        assert!(ends.len() == 1 && length(vsub(ends[0], [10.0, 0.0, 1.0])) < 1e-6, "{ends:?}");
        assert_eq!((still_bare(&ends, &[]), still_bare(&ends, &pieces)), (1, 0));
    }

    /// No corner: a run that goes on from the other's end, one beside it along an edge of its own length, one in the inside
    /// corner with it, 2 x 2 x 2 of metal shared, and one far off.
    #[test]
    fn runs_that_touch_otherwise_meet_at_no_corner_w622b() {
        let own = block([0.0, -2.0, 0.0], [10.0, 0.0, 2.0]);
        for (what, other) in [
            ("end to end", block([10.0, -2.0, 0.0], [20.0, 0.0, 2.0])),
            ("side by side", block([0.0, 0.0, 2.0], [10.0, 2.0, 4.0])),
            ("inside corner", block([8.0, -2.0, 0.0], [10.0, 8.0, 2.0])),
            ("apart", block([12.0, 0.0, 0.0], [14.0, 10.0, 2.0])),
        ] {
            assert!(end_corners(std::slice::from_ref(&own), &[other]).is_empty(), "{what}");
        }
    }

    /// The way round a cut the kernel refuses, along the flat faces of the earlier bead: the fillet over the cap loses
    /// the same 135.99; one across all of its section, 12 wide, leaves its two ends as one bead, 25 x 108 = 2700; one
    /// that only touches its end takes nothing. A round one has no flat faces to go by: that is told.
    #[test]
    fn a_cut_the_kernel_refuses_goes_by_the_flat_faces_or_is_told_w591() {
        let fillet = run(0, 120.0);
        let by_flats = |other: &Body| less_by_flats(&fillet, other);
        let Ok(Some(left)) = by_flats(&block([54.4, 0.0, 0.0], [65.6, 40.0, 2.0])) else { panic!("over the cap") };
        is("over the cap", left.as_ref(), 3000.0 - 11.2 * (2.0 * L - 2.0));
        let Ok(Some(left)) = by_flats(&block([54.0, -1.0, -1.0], [66.0, 10.0, 10.0])) else { panic!("cut in two") };
        is("cut in two", left.as_ref(), 2700.0);
        assert!(matches!(by_flats(&block([120.0, 0.0, 0.0], [160.0, L, L])), Ok(None)), "at its end");
        let pin = solidcraft_kernel::cylinder([60.0, 2.0, -5.0].into(), [0.0, 0.0, 1.0].into(), 1.5, 20.0).unwrap();
        assert!(by_flats(&pin).is_err(), "round");
        let cut = less_shared(std::slice::from_ref(&fillet), &[pin]);
        assert!(cut.left.is_some() && cut.refused == 0, "the plain cut does it");
    }
}
