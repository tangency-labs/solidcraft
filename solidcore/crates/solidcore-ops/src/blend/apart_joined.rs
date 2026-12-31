//! Not upstream (tangency-labs/solidcraft#42849): concave rounds that build one at a time and are
//! refused together, built apart and joined.
//!
//! The foot of a pocket with a round end, a bore along the middle of its floor: the foot is in two
//! runs, one on each side of the bore, and the round of each runs over the bore's lip and ends on
//! the bore. Wide enough, the two ends cross where the bore meets the pocket's end wall. Each end
//! is laid out on the edges the part had before the rounds, so neither one can end on the other,
//! together or in turns.
//!
//! A concave round only adds material, so the rounds together are the union of the part with each
//! of them. Here each run of picked edges (those joined through common vertices) is rounded on a
//! copy of the part, with every route a round asked alone has, and the copies are united.
//!
//! That is the shape asked for where the rounds are apart, and where they cross only near their
//! ends: the crease between them then runs out onto the faces they are rounded against, and each
//! round touches its own faces beyond it. Two rounds too wide for a floor between them cross all
//! along it, their crease ending on whatever the floor ended on, and nothing is left of the floor:
//! that is a size too large, and is left refused ([`creases_run_out`]).

use solidcore::blend::fillet_solver::p5::is_concave_edge;
use solidcore::geom::attribute::{ids, Attribute, AttributeHandle, AttributeHandlers, Behavior};
use solidcore::topology::{edge, vertex};
use solidcore::{Brep, EntityRef, FaceId, VertexId};

use super::{
    blend_expect, blend_impl_in, done, ends_the_work, native_places, Blend, BlendOptions, Corners,
    EdgeOverflow, InTurn, SplitEnds,
};
use crate::session::{read_body, with_body};
use crate::{Body, BooleanOp, Error, Result};

/// The call's name in the session's records.
const CALL: &str = "blend_apart_joined";

/// The attribute id of [`Before`]; below [`super::NOT_ROLLED_ONTO_ID`].
const BEFORE_ID: u64 = ids::USER_1 - 14;

/// The attribute id of [`Made`].
const MADE_ID: u64 = ids::USER_1 - 15;

/// The mark of a face the part had before the rounds: the runs with an edge on it. One mark for
/// all of them, since a face keeps one attribute of an id through a boolean.
#[derive(Debug, Clone, PartialEq)]
struct Before(Vec<usize>);

impl AttributeHandlers for Before {}

/// The mark of a face that the round of the run of this number made.
#[derive(Debug, Clone, PartialEq)]
struct Made(usize);

impl AttributeHandlers for Made {}

/// The value under the attribute id `id` on the face `f`.
fn on_face<T: AttributeHandlers + Clone>(b: &Brep, f: FaceId, id: u64) -> Option<T> {
    b.entity_attributes(EntityRef::Face(f))
        .iter()
        .filter(|(_, a)| a.attribute_id() == id)
        .find_map(|(_, a)| a.application_value::<T>().cloned())
}

/// The run whose round made the face `f`, `None` for a face the part had before: a round's own
/// list of its faces can hold one it ends on.
fn made_by(b: &Brep, f: FaceId) -> Option<usize> {
    if on_face::<Before>(b, f, BEFORE_ID).is_some() {
        return None;
    }
    on_face::<Made>(b, f, MADE_ID).map(|made| made.0)
}

/// The places in `ends` of the edges with these end vertices, in runs: two edges with a common
/// vertex are in one run. In the order of each run's first edge.
fn runs(ends: &[[Option<VertexId>; 2]]) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    for (i, own) in ends.iter().enumerate() {
        let meets = |run: &Vec<usize>| {
            run.iter()
                .filter_map(|&j| ends.get(j))
                .flatten()
                .flatten()
                .any(|v| own.contains(&Some(*v)))
        };
        let (met, mut apart): (Vec<_>, Vec<_>) = out.into_iter().partition(meets);
        let mut run: Vec<usize> = met.into_iter().flatten().collect();
        run.push(i);
        run.sort_unstable();
        apart.push(run);
        out = apart;
    }
    out.sort_unstable();
    out
}

/// Whether every crease between the rounds of two runs has an end where a face beside each of the
/// two meets it, which is where the rounds part again. A crease closed on itself has none.
fn creases_run_out(b: &Brep) -> solidcore::Result<bool> {
    let mut creases: Vec<([usize; 2], [Option<VertexId>; 2])> = Vec::new();
    for &e in b.edge_list() {
        let faces = edge::faces(b, e, None)?;
        let &[f, g] = faces.as_slice() else {
            continue;
        };
        if let (Some(i), Some(j)) = (made_by(b, f), made_by(b, g)) {
            if i != j {
                let ends = [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?];
                creases.push(([i.min(j), i.max(j)], ends));
            }
        }
    }
    let ends: Vec<_> = creases.iter().map(|&(_, ends)| ends).collect();
    for crease in runs(&ends) {
        let mut out = false;
        for &(between, ends) in crease.iter().filter_map(|&c| creases.get(c)) {
            for v in ends.into_iter().flatten() {
                let mut beside = [false; 2];
                for f in vertex::faces(b, v)? {
                    let Some(Before(on)) = on_face(b, f, BEFORE_ID) else {
                        continue;
                    };
                    for (run, beside) in between.iter().zip(&mut beside) {
                        *beside |= on.contains(run);
                    }
                }
                out |= beside == [true; 2];
            }
        }
        if !out {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The rounds of `each` on the edges at `edges` of `body` (through `order`), refused together,
/// built as the module says. `body` takes the result; the faces the rounds made, by index in its
/// face list. `None`, `body` untouched, where the edges are one run or one of them is not concave,
/// where a run alone is refused, and where the rounds cross other than near their ends.
///
/// # Errors
/// A stop of one of the rounds; the kernel's from the unions and the check of the result; and
/// [`Error::ChangedMeanwhile`] where another call changed `body` meanwhile.
pub(super) fn rounds_apart_joined(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    each: &[f64],
    options: BlendOptions,
    split: SplitEnds,
) -> Result<Option<Vec<usize>>> {
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let Some(places) = native_places(&snapshot, copied_order.as_ref(), edges)? else {
        return Ok(None);
    };
    let planned = with_body(CALL, &snapshot, |k, b| {
        let native = b.edge_list().to_vec();
        let picked: Vec<_> = places
            .iter()
            .filter_map(|&p| native.get(p).copied())
            .collect();
        let mut ends = Vec::with_capacity(picked.len());
        for &e in &picked {
            ends.push([edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]);
        }
        let runs = runs(&ends);
        if runs.len() < 2 {
            return Ok(None);
        }
        for &e in &picked {
            if !is_concave_edge(k, b, e)? {
                return Ok(None);
            }
        }
        let mut beside = Vec::with_capacity(runs.len());
        for run in &runs {
            let mut faces = Vec::new();
            for &e in run.iter().filter_map(|&at| picked.get(at)) {
                faces.extend(edge::faces(b, e, None)?);
            }
            beside.push(faces);
        }
        for f in b.face_list().to_vec() {
            let on =
                (0..beside.len()).filter(|&i| beside.get(i).is_some_and(|run| run.contains(&f)));
            b.add_attribute(
                EntityRef::Face(f),
                Attribute::application(BEFORE_ID, Behavior::Copy, Before(on.collect())),
            )?;
        }
        let expect = blend_expect(k, b, options.contract)?.judged_by(options.judge);
        Ok(Some((runs, expect)))
    })?;
    let Some((runs, expect)) = planned else {
        return Ok(None);
    };
    let inner = BlendOptions {
        // the caller's judge is asked of the body it keeps ([`done`] below)
        judge: None,
        // rounds asked together roll past a face lower than their radius
        edge_overflow: EdgeOverflow::RollPast,
        ..options
    };
    let mut joined: Option<Body> = None;
    for (i, run) in runs.iter().enumerate() {
        let alone = snapshot.copy()?;
        let at: Vec<usize> = run.iter().filter_map(|&e| places.get(e).copied()).collect();
        let sizes: Vec<f64> = run.iter().filter_map(|&e| each.get(e).copied()).collect();
        // a run is not in runs itself, so this is not reached again from there
        let made = match blend_impl_in(
            &alone,
            None,
            Blend::Round,
            &at,
            &sizes,
            &[],
            &[],
            Corners::Filled,
            inner,
            InTurn::No,
            split,
        ) {
            Ok(made) => made.made,
            Err(e) if ends_the_work(&e) => return Err(e),
            Err(_) => return Ok(None),
        };
        with_body(CALL, &alone, |_, b| {
            let faces = b.face_list().to_vec();
            for &f in made.iter().filter_map(|&m| faces.get(m)) {
                b.add_attribute(
                    EntityRef::Face(f),
                    Attribute::application(MADE_ID, Behavior::Copy, Made(i)),
                )?;
            }
            Ok(())
        })?;
        joined = match joined {
            None => Some(alone),
            Some(so_far) => crate::boolean::boolean(so_far, alone, BooleanOp::Union)?,
        };
        if joined.is_none() {
            return Ok(None);
        }
    }
    let Some(out) = joined else {
        return Ok(None);
    };
    if out.solid_count()? != snapshot.solid_count()?
        || !read_body(CALL, &out, |_, b| creases_run_out(b))?
    {
        return Ok(None);
    }
    let made = with_body(CALL, &out, |k, b| {
        if let Err(e) = done(k, b, expect, options.contract)? {
            return Ok(Err(e));
        }
        let mut made = Vec::new();
        for (i, f) in b.face_list().to_vec().into_iter().enumerate() {
            // as each round alone lists its faces
            if on_face::<Made>(b, f, MADE_ID).is_some() {
                made.push(i);
            }
            let marks: Vec<AttributeHandle> = b
                .entity_attributes(EntityRef::Face(f))
                .iter()
                .filter(|(_, a)| [BEFORE_ID, MADE_ID].contains(&a.attribute_id()))
                .map(|&(h, _)| h)
                .collect();
            for h in marks {
                b.remove_attribute(EntityRef::Face(f), h)?;
            }
        }
        Ok(Ok::<_, Error>(made))
    })??;
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::disallowed_methods,
        reason = "the tests' own closed forms"
    )]
    use super::*;

    /// A block 20 x 12 x 10 with a slot `width` wide and 6 deep along x, and the two edges at the
    /// slot's foot, by place.
    fn slotted(width: f64) -> (Body, Vec<usize>) {
        crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
            .unwrap();
        let block = crate::make_box([0.0; 3], [20.0, 12.0, 10.0]).unwrap();
        let slot = crate::make_box([-1.0, 6.0 - 0.5 * width, 4.0], [22.0, width, 7.0]).unwrap();
        let body = crate::boolean::boolean(block, slot, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let feet = with_body("slotted", &body, |k, b| {
            let mut feet = Vec::new();
            for (i, e) in b.edge_list().to_vec().into_iter().enumerate() {
                if is_concave_edge(k, b, e)? {
                    feet.push(i);
                }
            }
            Ok(feet)
        })
        .unwrap();
        assert_eq!(feet.len(), 2);
        (body, feet)
    }

    fn joined(body: &Body, feet: &[usize]) -> Option<Vec<usize>> {
        let options = BlendOptions::default();
        rounds_apart_joined(body, None, feet, &[2.0; 2], options, SplitEnds::No).unwrap()
    }

    /// Rounds of 2 on both feet of a slot 5 wide leave 1 of its floor. Each adds a square of side 2
    /// less a quarter disc along the slot's 20.
    #[test]
    fn rounds_that_stay_apart_each_add_their_own() {
        let (body, feet) = slotted(5.0);
        assert_eq!(joined(&body, &feet).unwrap().len(), 2);
        let expected = 2400.0 - 5.0 * 6.0 * 20.0 + 2.0 * 20.0 * (4.0 - std::f64::consts::PI);
        assert!((body.volume(1e-12).unwrap() - expected).abs() < 1e-9);
    }

    /// In a slot 3 wide the same rounds each build alone, but cross all along it: their union has
    /// a ridge where the floor was. That size is too large, and the part is left as it was.
    #[test]
    fn rounds_that_leave_no_floor_between_them_are_not_joined() {
        let (body, feet) = slotted(3.0);
        assert!(joined(&body, &feet).is_none());
        assert!((body.volume(1e-12).unwrap() - (2400.0 - 3.0 * 6.0 * 20.0)).abs() < 1e-9);
    }
}
