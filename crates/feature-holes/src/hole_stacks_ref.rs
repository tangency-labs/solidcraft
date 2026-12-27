//! The pre-index implementations, kept as the reference the parity tests compare against: the
//! pairing of walls into bores with its all-pairs loops, and the stacks pass that scans every
//! slot for every line and every free slot against every other. The comparison predicates are
//! the module's own (`one_cylinder`, `slot_of`, `line_takes_slot`, `same_slot_line`), so the
//! `cfg(test)` counters count the same calls on both sides.

use super::*;

/// The all-pairs pairing of walls into bores.
pub(super) fn pair_walls_ref(walls: &[Wall]) -> Vec<Bore> {
    let mut out = Vec::new();
    let mut used = vec![false; walls.len()];
    // Pieces of one cylinder: the sheet model cuts a hole's wall as two half faces, each with
    // two sides on one diameter and no seam. Two halves of one cylinder — the same axis line,
    // the same radius, the same extent — close into one round hole before slots pair, so
    // halves of two different holes cannot pair as a slot across the gap between them.
    for (i, a) in walls.iter().enumerate() {
        let Some(oa) = a.opening else { continue };
        if used.get(i).copied().unwrap_or(true) {
            continue;
        }
        for (j, b) in walls.iter().enumerate().skip(i + 1) {
            if used.get(i).copied().unwrap_or(true) || used.get(j).copied().unwrap_or(true) {
                continue;
            }
            let Some(ob) = b.opening else { continue };
            if !one_cylinder(a, b) || oa.dot(ob) > -0.9 {
                continue;
            }
            if let Some(x) = used.get_mut(i) {
                *x = true;
            }
            if let Some(y) = used.get_mut(j) {
                *y = true;
            }
            out.push(Bore {
                point: a.point,
                axis: a.axis,
                d: 2.0 * a.radius,
                t: a.t,
                slot: None,
                faces: union(&a.faces, &b.faces),
                rims: union(&a.rims, &b.rims),
            });
        }
    }
    for (i, a) in walls.iter().enumerate() {
        let Some(oa) = a.opening else { continue };
        if used.get(i).copied().unwrap_or(true) {
            continue;
        }
        for (j, b) in walls.iter().enumerate().skip(i + 1) {
            if used.get(i).copied().unwrap_or(true) || used.get(j).copied().unwrap_or(true) {
                continue;
            }
            let Some(ob) = b.opening else { continue };
            let Some((point, axis, t, slot)) = slot_of(a, oa, b, ob) else {
                continue;
            };
            if let Some(x) = used.get_mut(i) {
                *x = true;
            }
            if let Some(y) = used.get_mut(j) {
                *y = true;
            }
            out.push(Bore { point, axis, d: 2.0 * a.radius, t, slot: Some(slot), faces: union(&a.faces, &b.faces), rims: union(&a.rims, &b.rims) });
        }
    }
    // The pieces of a hole a keyway or notch interrupts: coaxial partial walls of one radius
    // and extent, which together reach more than half a turn and [`KEYWAY_OVER`] more. A slot-end
    // candidate the slot pass could not pair is one more piece: a split wall's piece of about
    // half a turn looks like a slot's end.
    let loose = |w: &Wall| w.piece || w.opening.is_some();
    for (i, a) in walls.iter().enumerate() {
        if !loose(a) || used.get(i).copied().unwrap_or(true) {
            continue;
        }
        let mut members = vec![i];
        for (j, b) in walls.iter().enumerate().skip(i + 1) {
            if loose(b) && !used.get(j).copied().unwrap_or(true) && one_cylinder(a, b) {
                members.push(j);
            }
        }
        let group: Vec<&Wall> = members.iter().filter_map(|m| walls.get(*m)).collect();
        let covered: f64 = group.iter().map(|w| w.covered).sum();
        if covered <= std::f64::consts::PI + KEYWAY_OVER {
            continue;
        }
        let mut faces = Vec::new();
        let mut rims = Vec::new();
        for w in &group {
            faces = union(&faces, &w.faces);
            rims = union(&rims, &w.rims);
        }
        for m in members {
            if let Some(x) = used.get_mut(m) {
                *x = true;
            }
        }
        out.push(Bore { point: a.point, axis: a.axis, d: 2.0 * a.radius, t: a.t, slot: None, faces, rims });
    }
    for (i, w) in walls.iter().enumerate() {
        if w.opening.is_some() || w.piece || used.get(i).copied().unwrap_or(true) {
            continue; // an unpaired partial wall is not a bore
        }
        out.push(Bore { point: w.point, axis: w.axis, d: 2.0 * w.radius, t: w.t, slot: None, faces: w.faces.clone(), rims: w.rims.clone() });
    }
    out
}

/// The stacks among bodies' bores, with every slot scanned for every line.
pub(super) fn stacks_ref(bodies: &[&[Bore]], o: &Options) -> Result<Stacks> {
    let refs: Vec<(usize, usize)> = bodies.iter().enumerate().flat_map(|(b, bs)| (0..bs.len()).map(move |i| (b, i))).collect();
    let bore = |r: usize| -> Option<&Bore> { refs.get(r).and_then(|&(b, i)| bodies.get(b).and_then(|bs| bs.get(i))) };
    let mut crosses: u64 = 0;
    let mut parent: Vec<usize> = (0..refs.len()).collect();
    let (rounds, slots): (Vec<usize>, Vec<usize>) = (0..refs.len()).partition(|&i| bore(i).is_some_and(|b| b.slot.is_none()));
    // Round holes join through buckets of their lines' feet (each line's nearest point to the
    // origin): lines within `axis_tolerance` have feet in the same or a neighbouring bucket,
    // so only those are compared, exactly.
    let cell = o.axis_tolerance.max(1e-9);
    let mut cells: BTreeMap<[i64; 3], Vec<usize>> = BTreeMap::new();
    for &r in &rounds {
        if let Some(b) = bore(r)
            && let Some(c) = foot(b, cell)
        {
            cells.entry(c).or_default().push(r);
        }
    }
    for (here, members) in &cells {
        for dx in -1i64..=1 {
            for dy in -1i64..=1 {
                for dz in -1i64..=1 {
                    // A bore far enough out to saturate its bucket has no representable
                    // neighbour past the edge: checked adds skip that cell instead of
                    // overflowing.
                    let (Some(nx), Some(ny), Some(nz)) = (here[0].checked_add(dx), here[1].checked_add(dy), here[2].checked_add(dz)) else {
                        continue;
                    };
                    let Some(others) = cells.get(&[nx, ny, nz]) else {
                        continue;
                    };
                    for &i in members {
                        for &j in others {
                            if i >= j {
                                continue; // each pair once, over both buckets
                            }
                            crosses += 1;
                            if crosses > MAX_CROSSES {
                                return Err(too_many());
                            }
                            let (Some(a), Some(b)) = (bore(i), bore(j)) else {
                                continue;
                            };
                            if parallel(a.axis, b.axis) && apart(a, b) <= o.axis_tolerance {
                                join(&mut parent, i, j);
                            }
                        }
                    }
                }
            }
        }
    }
    // Each line of round holes, and the slots its axis runs through.
    let mut threaded = vec![false; refs.len()];
    let mut lines: Vec<Line> = Vec::new();
    for members in groups(&mut parent, &rounds) {
        let Some(first) = members.first().and_then(|&i| bore(i)) else {
            continue;
        };
        let (p, axis) = (first.point, canonical(first.axis));
        let mut members = members;
        let mut taken: Vec<(usize, (f64, f64))> = Vec::new();
        for &s in &slots {
            crosses += 1;
            if crosses > MAX_CROSSES {
                return Err(too_many());
            }
            if let Some(sl) = bore(s)
                && line_takes_slot(sl, axis, p, o.axis_tolerance)
            {
                taken.push((s, extent(sl, p, axis)));
            }
        }
        join_reached_slots_ref(&mut members, &mut threaded, &taken, |m| bore(m).map(|b| extent(b, p, axis)), o.touching);
        lines.push(Line { point: p, axis, members });
    }
    // Slots that no round hole runs through, on one centre line: the axis through the middle
    // of the length they share.
    let free: Vec<usize> = slots.iter().copied().filter(|&s| !threaded.get(s).copied().unwrap_or(true)).collect();
    for (k, &i) in free.iter().enumerate() {
        for &j in free.iter().skip(k + 1) {
            crosses += 1;
            if crosses > MAX_CROSSES {
                return Err(too_many());
            }
            if let (Some(a), Some(b)) = (bore(i), bore(j))
                && same_slot_line(a, b, o.axis_tolerance)
            {
                join(&mut parent, i, j);
            }
        }
    }
    for members in groups(&mut parent, &free) {
        let Some(first) = members.first().and_then(|&i| bore(i)) else {
            continue;
        };
        let Some(sa) = first.slot else { continue };
        // A chain of slots can run past the end of where it began (slots centred at 0, 5,
        // 10 and 15 mm): every pair meets its neighbour, but no one axis runs through all.
        // Cut the chain into runs that share a centre interval, earliest first, and run
        // each run's axis through the middle of what it shares.
        let mut spans: Vec<(f64, f64, usize)> = members
            .iter()
            .filter_map(|&i| bore(i).map(|h| (i, h)))
            .filter_map(|(i, h)| {
                let s = h.slot?;
                let c = (h.point - first.point).dot(sa.along);
                let half = ((s.length - h.d) / 2.0).max(0.0);
                Some((c, half, i))
            })
            .collect();
        spans.sort_by_erased(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
        let mut run: Vec<usize> = Vec::new();
        let mut lo = f64::NEG_INFINITY;
        let mut hi = f64::INFINITY;
        for (c, half, i) in spans {
            if lo.max(c - half) > hi.min(c + half) && !run.is_empty() {
                let mid = lo / 2.0 + hi / 2.0;
                lines.push(Line { point: first.point + sa.along * mid, axis: canonical(first.axis), members: std::mem::take(&mut run) });
                lo = f64::NEG_INFINITY;
                hi = f64::INFINITY;
            }
            run.push(i);
            lo = lo.max(c - half);
            hi = hi.min(c + half);
        }
        if !run.is_empty() {
            let mid = lo / 2.0 + hi / 2.0;
            lines.push(Line { point: first.point + sa.along * mid, axis: canonical(first.axis), members: run });
        }
    }
    // Along each line, runs of extents that sit within `touching`, one layer per body's
    // stretch: a clevis around its lug gives two layers of one body.
    let mut in_stack = vec![false; refs.len()];
    let mut out = Vec::new();
    for line in &lines {
        let mut pieces: Vec<(f64, f64, usize)> = Vec::new();
        for &m in &line.members {
            if let Some(h) = bore(m) {
                let (t0, t1) = extent(h, line.point, line.axis);
                pieces.push((t0, t1, m));
            }
        }
        pieces.sort_by_erased(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut runs: Vec<Vec<(f64, f64, usize)>> = Vec::new();
        let mut reach = f64::NEG_INFINITY;
        for piece in pieces {
            match runs.last_mut() {
                Some(run) if piece.0 <= reach + o.touching => {
                    run.push(piece);
                    reach = reach.max(piece.1);
                }
                _ => {
                    runs.push(vec![piece]);
                    reach = piece.1;
                }
            }
        }
        for run in runs {
            let mut layers: Vec<(Layer, Vec<usize>)> = Vec::new();
            for (t0, t1, m) in &run {
                let (Some(h), Some(&(body, _))) = (bore(*m), refs.get(*m)) else {
                    continue;
                };
                let layer = Layer { body, d: h.d, t: [*t0, *t1], slot: h.slot };
                match layers.last_mut() {
                    Some((l, ids)) if l.body == body => {
                        l.t[0] = l.t[0].min(layer.t[0]);
                        l.t[1] = l.t[1].max(layer.t[1]);
                        if layer.d < l.d {
                            l.d = layer.d;
                            l.slot = layer.slot;
                        }
                        ids.push(*m);
                    }
                    _ => layers.push((layer, vec![*m])),
                }
            }
            let distinct: std::collections::BTreeSet<usize> = layers.iter().map(|(l, _)| l.body).collect_btree_set();
            if distinct.len() < 2 {
                continue;
            }
            let t_start = layers.iter().map(|(l, _)| l.t[0]).fold(f64::INFINITY, f64::min);
            let t_end = layers.iter().map(|(l, _)| l.t[1]).fold(f64::NEG_INFINITY, f64::max);
            for (_, ids) in &layers {
                for i in ids {
                    if let Some(x) = in_stack.get_mut(*i) {
                        *x = true;
                    }
                }
            }
            let layers = layers
                .into_iter()
                .map(|(mut l, _)| {
                    l.t[0] -= t_start;
                    l.t[1] -= t_start;
                    l
                })
                .collect();
            out.push(Stack {
                axis: line.axis,
                start: line.point + line.axis * t_start,
                grip: t_end - t_start,
                end: line.point + line.axis * t_end,
                layers,
            });
        }
    }
    out.sort_by_erased(|a, b| a.start.x.total_cmp(&b.start.x).then(a.start.y.total_cmp(&b.start.y)).then(a.start.z.total_cmp(&b.start.z)));
    let lone = (0..refs.len())
        .filter(|i| !in_stack.get(*i).copied().unwrap_or(true))
        .filter_map(|i| {
            let (body, bore) = refs.get(i).copied()?;
            let h = bodies.get(body)?.get(bore)?;
            // The stack's way round: the largest component negative, so a lone hole
            // reports from its top, and its entry point and depth come with it.
            let axis = canonical(h.axis);
            let t = if axis.dot(h.axis) >= 0.0 { h.t } else { [-h.t[1], -h.t[0]] };
            Some(Lone { body, at: h.point + axis * t[0], axis, d: h.d, depth: t[1] - t[0], slot: h.slot })
        })
        .collect();
    Ok(Stacks { stacks: out, lone })
}

/// The slots of `taken` that join a line, let in pass by pass: each pass tries the slots still
/// out against what the last pass let in (first the members' stretches), until a pass lets none
/// in. The pass does the same with one sort ([`join_reached_slots`]).
pub(super) fn join_reached_slots_ref(
    members: &mut Vec<usize>,
    threaded: &mut [bool],
    taken: &[(usize, (f64, f64))],
    stretch_of: impl Fn(usize) -> Option<(f64, f64)>,
    touching: f64,
) {
    let mut joined = vec![false; taken.len()];
    let mut newly: Vec<(f64, f64)> = members.iter().filter_map(|&m| stretch_of(m)).collect();
    while !newly.is_empty() {
        let mut next = Vec::new();
        for (&(_, st), j) in taken.iter().zip(joined.iter_mut()) {
            if !*j && newly.iter().any(|&(m0, m1)| m0 <= st.1 + touching && st.0 <= m1 + touching) {
                *j = true;
                next.push(st);
            }
        }
        newly = next;
    }
    for (&(s, _), _) in taken.iter().zip(&joined).filter(|&(_, &j)| j) {
        members.push(s);
        if let Some(x) = threaded.get_mut(s) {
            *x = true;
        }
    }
}
