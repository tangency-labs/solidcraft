//! Not upstream (tangency-labs/solidcraft#42849): concave rounds on runs of edges apart from each
//! other whose ends cross at an opening between the runs, built apart and joined.
//!
//! The foot of a pocket with a round end, a bore along the middle of its floor: the foot is in two
//! runs, one on each side of the bore, and the round of each runs over the bore's lip and ends on
//! the bore. Wide enough, the two ends cross where the bore meets the pocket's end wall. Each end
//! is laid out on the edges the part had before the rounds, so neither one can end on the other,
//! together or in turns. Whether the ends cross is an event of the geometry, read before anything
//! is built: the kernel decides it ([`solidcore::blend::ends_crossing`], whose note says how).
//!
//! A concave round only adds material, so the rounds together are the union of the part with each
//! of them. Where the event holds, each run of picked edges (those joined through common vertices)
//! is rounded on a copy of the part, with every route a round asked alone has, and the copies are
//! united. Nothing else is tried.
//!
//! That is the shape asked for where the rounds cross only near their ends: the crease between
//! them runs out onto the faces they are rounded against, and each round touches its own faces
//! beyond it. The result is held to that ([`creases_run_out`]) and refused otherwise.

use solidcore::blend::ends_crossing::{crossing, ends_of, may_apply, runs, EndsCrossing};
use solidcore::geom::attribute::{ids, Attribute, AttributeHandle, AttributeHandlers, Behavior};
use solidcore::topology::{edge, vertex};
use solidcore::{Brep, EdgeId, EntityRef, FaceId, VertexId};

use super::{
    blend_expect, blend_impl_in, done, native_places, Asked, Blend, BlendOptions, Blended, Corners,
    EdgeOverflow, InTurn,
};
use crate::session::{read_body, with_body};
use crate::{Body, BooleanOp, Error, FitKind, Result, RoomReason};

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

/// The refusal where the ends cross at `at` and the rounds do not build: too large, naming as the
/// estimate the radius under which rounds of one radius do not reach each other there.
fn refusal(at: EndsCrossing) -> Error {
    Error::TooLarge {
        size: at.apart_up_to,
        kind: FitKind::Radius,
        at: Some([at.at.x, at.at.y, at.at.z]),
        face: None,
        why: Some(RoomReason::CornerNotBuilt),
        builds: false,
        below: None,
    }
}

/// The edges of `b` at `places` of its edge list.
fn edges_at(b: &Brep, places: &[usize]) -> Vec<EdgeId> {
    let native = b.edge_list();
    places
        .iter()
        .filter_map(|&p| native.get(p).copied())
        .collect()
}

/// The rounds `asked` of `body` where the ends of two runs of them cross at an opening, built as
/// the module says. `body` takes the result. A read of its topology comes first ([`may_apply`]),
/// so that a round of any other edges costs no copy.
///
/// `None`, `body` untouched, only where the ends do not cross: then the blend goes on as before.
///
/// # Errors
/// Once they cross, `body` untouched: the refusal of a run alone; [`Error::TooLarge`]
/// ([`refusal`]) where the union is not one body as before or its creases do not run out; the
/// kernel's from the unions and the check of the result; a stop of the work; and
/// [`Error::ChangedMeanwhile`] where another call changed `body` meanwhile.
pub(super) fn rounds_crossing_at_an_opening(
    body: &Body,
    asked: Asked<'_>,
    options: BlendOptions,
) -> Result<Option<Blended>> {
    let Asked {
        order,
        edges,
        each,
        edge_turns,
        split,
    } = asked;
    if edges.len() < 2 {
        return Ok(None);
    }
    let Some(places) = native_places(body, order, edges)? else {
        return Ok(None);
    };
    if !read_body(CALL, body, |k, b| may_apply(k, b, &edges_at(b, &places)))? {
        return Ok(None);
    }
    // the places are in the native edge list, which a copy keeps
    let (snapshot, seen) = body.copy_counted()?;
    let planned = with_body(CALL, &snapshot, |k, b| {
        let picked = edges_at(b, &places);
        let Some(at) = crossing(k, b, &picked, each)? else {
            return Ok(None);
        };
        let runs = runs(&ends_of(b, &picked)?);
        let mut beside = Vec::new();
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
        Ok(Some((at, runs, expect)))
    })?;
    let Some((at, runs, expect)) = planned else {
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
        let own: Vec<usize> = run.iter().filter_map(|&e| places.get(e).copied()).collect();
        let sizes: Vec<f64> = run.iter().filter_map(|&e| each.get(e).copied()).collect();
        let turns: Vec<_> = run
            .iter()
            .filter_map(|&e| edge_turns.get(e).copied())
            .collect();
        // a run is not in runs itself, so this is not reached again from there
        let made = blend_impl_in(
            &alone,
            None,
            Blend::Round,
            &own,
            &sizes,
            &turns,
            &[],
            Corners::Filled,
            inner,
            InTurn::No,
            split,
        )?
        .made;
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
            return Err(refusal(at));
        }
    }
    let Some(out) = joined else {
        return Err(refusal(at));
    };
    if out.solid_count()? != snapshot.solid_count()?
        || !read_body(CALL, &out, |_, b| creases_run_out(b))?
    {
        return Err(refusal(at));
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
    Ok(Some(Blended {
        dropped: vec![false; edges.len()],
        holes: Vec::new(),
        made,
    }))
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::disallowed_methods,
        reason = "the tests' own closed forms"
    )]
    use super::*;
    use crate::blend::SplitEnds;
    use solidcore::blend::fillet_solver::p5::is_concave_edge;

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

    /// A slot's feet are apart, and at 2 leave 1 of a floor 5 wide or cross all along one 3 wide.
    /// Neither is a crossing at an opening the rounds part again from: the blend goes on as before
    /// and the part is left as it was.
    #[test]
    fn a_slot_s_feet_do_not_cross_at_an_opening() {
        for width in [5.0, 3.0] {
            let (body, feet) = slotted(width);
            let before = body.volume(1e-12).unwrap();
            let asked = Asked {
                order: None,
                edges: &feet,
                each: &[2.0; 2],
                edge_turns: &[],
                split: SplitEnds::No,
            };
            let made = rounds_crossing_at_an_opening(&body, asked, BlendOptions::default());
            assert!(made.unwrap().is_none(), "{width}");
            assert!((body.volume(1e-12).unwrap() - before).abs() < 1e-12);
        }
    }
}
