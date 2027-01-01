//! Studs of unlike thickness picked for one stud weld: a weld each thickness, for a weld's symbol gives one size. Each click
//! that is no stud goes with the stud it lies nearest to, but one on which none stands is a place for a stud of the size typed.

use solidcraft_kernel::{Body, FaceSurface, face_surface};

use super::{BELOW_REACH, Picked, TOUCH, arr, distance, distance_within, dot, vsub};

/// The places in `picks` of the picks of each weld, in their order. `typed`: the diameter typed (mm), and which of `picks`
/// are fixed points; none where no size is known.
pub(super) fn split(parts: &[(&str, &Body)], picks: &[Picked], typed: Option<(f64, &[bool])>) -> Vec<Vec<usize>> {
    let fixed = |k: usize| typed.is_some_and(|(_, points)| points.get(k) == Some(&true));
    let radius = |p: &Picked| {
        let body = parts.get(p.part)?.1;
        let of = |face: usize| if let Some(FaceSurface::Cylinder { radius, .. }) = face_surface(body, face) { Some(radius) } else { None };
        if !p.edge {
            return of(p.index);
        }
        let edges = body.edge_faces_and_points();
        edges.get(p.index)?.0.iter().filter_map(|&f| of(f as usize)).reduce(f64::max)
    };
    let clicks = || picks.iter().enumerate().filter(|(k, _)| !fixed(*k)).map(|(_, p)| p);
    let round: Vec<(usize, f64)> = clicks().filter_map(|p| Some((p.part, radius(p)?))).collect();
    // (a tube picked as what a thinner one stands on is no stud, w831)
    let stands = |thin: usize, on: usize| {
        let edges = parts[thin].1.edge_faces_and_points();
        edges.iter().flat_map(|(_, pts)| pts).any(|p| distance_within(parts[on].1, arr(*p), BELOW_REACH) <= BELOW_REACH)
    };
    let mut studs: Vec<(usize, f64)> = Vec::new();
    for &(part, r) in &round {
        let carries = round.iter().any(|&(other, thin)| other != part && thin < r - TOUCH && stands(other, part));
        if !carries && !studs.iter().any(|(own, _)| *own == part) {
            studs.push((part, r));
        }
    }
    // as the builder lays them: each stud takes the nearest click on what it stands on; one left over, and every fixed point
    // that lies on no stud, is a place of its own
    let mut places: Vec<usize> = Vec::new();
    if typed.is_some() && !studs.is_empty() {
        let own = |p: &Picked| studs.iter().any(|(part, _)| *part == p.part);
        places = (0..picks.len()).filter(|&k| !fixed(k) && !picks[k].edge && !own(&picks[k])).collect();
        for &(part, _) in &studs {
            let on = clicks().find(|p| p.part == part).and_then(|p| p.at);
            let off = |k: usize| picks[k].at.zip(on).map_or(f64::INFINITY, |(a, b)| dot(vsub(a, b), vsub(a, b)));
            let taken = places.iter().copied().filter(|&k| stands(part, picks[k].part)).min_by(|&a, &b| off(a).total_cmp(&off(b)));
            places.retain(|&k| Some(k) != taken);
        }
        let on_stud = |at: [f64; 3]| studs.iter().any(|&(part, _)| distance_within(parts[part].1, at, TOUCH) <= TOUCH);
        places.extend((0..picks.len()).filter(|&k| fixed(k) && picks[k].at.is_some_and(|at| !on_stud(at))));
    }
    let mut sizes: Vec<(f64, Vec<usize>)> = Vec::new();
    for (k, p) in picks.iter().enumerate() {
        let own = studs.iter().find(|(part, _)| *part == p.part).or_else(|| {
            let off = |part: usize| p.at.map_or(0.0, |at| distance(parts[part].1, at));
            studs.iter().min_by(|a, b| off(a.0).total_cmp(&off(b.0)))
        });
        let r = match typed {
            Some((d, _)) if places.contains(&k) => d / 2.0,
            _ => own.map_or(0.0, |(_, r)| *r),
        };
        match sizes.iter_mut().find(|(size, _)| (size - r).abs() <= TOUCH) {
            Some((_, taken)) => taken.push(k),
            None => sizes.push((r, vec![k])),
        }
    }
    sizes.into_iter().map(|(_, taken)| taken).collect()
}
