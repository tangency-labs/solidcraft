//! Not upstream (tangency-labs/solidcraft#41179): the chamfer of an edge whose two faces run
//! smoothly into each other at an end (a loft's corner edge up to a circle), which the blend
//! executives build with one offset for the whole edge, too wide at one end and next to nothing at
//! the other. The kernel decides which edges are such and lays out where the chamfer's lines run
//! ([`solidcore::blend::tangent_end`]); this skins the tool through them and cuts it.

use solidcore::blend::tangent_end::{plan, runs_smooth, EdgeTool};
use solidcore::geom::attribute::{Attribute, AttributeHandle, Behavior};
use solidcore::query::face::p1::point_on_face;
use solidcore::topology::{edge, Brep, EdgeId, FaceId};
use solidcore::EntityRef;

use super::{
    blend_expect, done, first_faces, solids_and_shells, Along, RunOutMade, RUN_OUT_MADE_ID,
    TURN_MADE_ID,
};
use crate::body::{make_box, Body, Contract, FinishJudge};
use crate::boolean::boolean;
use crate::session::{read_body, with_body};
use crate::sweep::{loft, Curve};
use crate::{BooleanOp, Error, Result};

/// Marks face `f` of `b` as made, under the attribute id `id`, through every split and copy.
///
/// # Errors
/// The kernel's, for a face `b` does not have.
fn mark(b: &mut Brep, f: FaceId, id: u64) -> solidcore::Result<()> {
    b.add_attribute(
        EntityRef::Face(f),
        Attribute::application(id, Behavior::Copy, RunOutMade),
    )?;
    Ok(())
}

/// The mark of [`mark`] on `f` under `id`, if it carries one.
fn marked(b: &Brep, f: FaceId, id: u64) -> Option<AttributeHandle> {
    b.entity_attributes(EntityRef::Face(f))
        .iter()
        .find(|(_, a)| a.attribute_id() == id)
        .map(|&(h, _)| h)
}

/// The tool as a body, every face the skin makes marked ([`RunOutMade`]) and
/// the ones that keep it in front of the faces its edge ends on not.
///
/// # Errors
/// The kernel's errors from the skin and the marks.
fn tool(tool: &EdgeTool) -> Result<Body> {
    let sections: Vec<Vec<Curve>> = tool
        .sections
        .iter()
        .map(|s| {
            let s = s.map(|p| [p.x, p.y, p.z]);
            s.iter()
                .zip(s.iter().cycle().skip(1))
                .map(|(&start, &end)| Curve::Line { start, end })
                .collect()
        })
        .collect();
    let body = loft(&sections, 3, true)?;
    with_body("tangent_end", &body, |_, b| {
        for f in b.face_list().to_vec() {
            mark(b, f, RUN_OUT_MADE_ID)?;
        }
        Ok(())
    })?;
    // kept in front of the flat faces the edge ends on, by a box behind each
    let mut kept = body;
    for stop in &tool.stops {
        let behind = make_box([0.0; 3], stop.sides)?;
        behind.transform(&stop.place)?;
        kept = boolean(kept, behind, BooleanOp::Subtract)?.ok_or(Error::Unsupported(
            "a chamfer's tool lies behind the face its edge ends on",
        ))?;
    }
    Ok(kept)
}

/// The chamfer's sizes.
#[derive(Clone, Copy)]
pub(super) enum Ask<'a> {
    /// One distance on both faces, an edge each.
    Equal(&'a [f64]),
    /// Two distances, the first along the face [`Along`] gives.
    Sides(Along<'a>, [f64; 2]),
}

/// The chamfer of `body`'s edges `edges` (through `order`, or the body's own edge order) as `ask`
/// says: those that run smooth at an end and those that meet one there or at its other end
/// (`all`: every one) cut by the tools through their lines ([`plan`]), after `others` has chamfered the rest. `others` is given a copy of `body`, its order
/// and which edges those are, and gives the chamfered copy and the faces it made; it is not called
/// where there are none. The faces made are returned by index in `body`'s native face list.
/// `None` where no edge is such a one.
///
/// # Errors
/// `body` is untouched: [`Error::Unsupported`] where the cuts are not the chamfer asked for
/// ([`laid_out`]); the kernel's errors from the reads, the skins and the cuts; those of `others`;
/// the contract's refusals; [`Error::ChangedMeanwhile`] where another call changed `body` while the chamfer was
/// built.
#[allow(clippy::too_many_arguments)]
pub(super) fn chamfer_to_tangent_end(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    ask: Ask<'_>,
    all: bool,
    contract: Contract,
    judge: Option<FinishJudge>,
    others: impl FnOnce(&Body, Option<&crate::Order>, &[bool]) -> Result<Option<(Body, Vec<usize>)>>,
) -> Result<Option<Vec<usize>>> {
    // a cheap read first, so a chamfer of any other edges costs no copy
    let cut = read_body("tangent_end", body, |k, b| {
        let edge_order = order.map_or_else(|| b.edge_list(), |o| o.edges.as_slice());
        let picked: Vec<Option<EdgeId>> = edges
            .iter()
            .map(|&i| edge_order.get(i).copied())
            .map(|e| e.filter(|e| b.edge_list().contains(e)))
            .collect();
        let mut ends = Vec::new();
        for &e in picked.iter().flatten() {
            if all || runs_smooth(k, b, e)? {
                let (start, end) = edge::start_end_vertices(b, e)?;
                ends.extend([start, end].into_iter().flatten());
            }
        }
        // one that ends on such an edge goes with it, so both are measured the same way
        let mut cut = Vec::new();
        for e in picked {
            let (start, end) = match e {
                Some(e) => edge::start_end_vertices(b, e)?,
                None => (None, None),
            };
            cut.push([start, end].iter().flatten().any(|v| ends.contains(v)));
        }
        Ok(Ok::<_, Error>(cut))
    })??;
    if !cut.contains(&true) {
        return Ok(None);
    }
    let laid_out = laid_out(body, order, edges, ask, &cut, contract, judge, others)?;
    laid_out.map(Some).ok_or(Error::Unsupported(
        "the chamfer of an edge whose faces run smoothly into each other could not be laid out",
    ))
}

/// [`chamfer_to_tangent_end`] with the edges to cut through their lines marked in `cut`. `None`,
/// `body` untouched, where that is not the chamfer asked for: no edge has a plan; a tool meets the
/// part anywhere but on the chamfer's own face; a chamfer is not proved to have its size all along
/// its edge ([`EdgeTool::keeps_its_size`]); the part comes apart, or a hollow in it opens; `others`
/// gives nothing.
///
/// # Errors
/// Those of [`chamfer_to_tangent_end`] but the first.
#[allow(clippy::too_many_arguments)]
fn laid_out(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    ask: Ask<'_>,
    cut: &[bool],
    contract: Contract,
    judge: Option<FinishJudge>,
    others: impl FnOnce(&Body, Option<&crate::Order>, &[bool]) -> Result<Option<(Body, Vec<usize>)>>,
) -> Result<Option<Vec<usize>>> {
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let planned = with_body("tangent_end", &snapshot, |k, b| {
        let edge_order = copied_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let mut picked = Vec::new();
        for &i in edges {
            match edge_order.get(i) {
                Some(&e) if b.edge_list().contains(&e) && !picked.contains(&e) => picked.push(e),
                _ => return Ok(Ok(None)),
            }
        }
        let first = match ask {
            Ask::Equal(_) => None,
            Ask::Sides(along, _) => match first_faces(k, b, copied_order.as_ref(), &picked, along)?
            {
                Some(faces) => Some(faces),
                None => return Ok(Ok(None)),
            },
        };
        let mut tools = Vec::new();
        for (i, (&e, &cut)) in picked.iter().zip(cut).enumerate() {
            let distances = match ask {
                Ask::Equal(each) => each.get(i).map(|&d| [d, d]),
                Ask::Sides(_, distances) => Some(distances),
            };
            let first = first.as_ref().and_then(|f| f.get(i)).copied();
            tools.push(match distances {
                Some(distances) if cut => plan(k, b, e, first, distances)?,
                _ => None,
            });
        }
        let expect = blend_expect(k, b, contract)?.judged_by(judge);
        Ok(Ok::<_, Error>(Some((tools, expect))))
    })??;
    let Some((planned, expect)) = planned else {
        return Ok(None);
    };
    let rest: Vec<bool> = planned.iter().map(Option::is_none).collect();
    let tools: Vec<EdgeTool> = planned.into_iter().flatten().collect();
    if tools.is_empty() {
        return Ok(None);
    }
    let whole = solids_and_shells(&snapshot)?;
    let mut out = if rest.contains(&true) {
        let Some((chamfered, made)) = others(&snapshot, copied_order.as_ref(), &rest)? else {
            return Ok(None);
        };
        with_body("tangent_end", &chamfered, |_, b| {
            let faces = b.face_list().to_vec();
            for f in made.iter().filter_map(|&i| faces.get(i)) {
                mark(b, *f, TURN_MADE_ID)?;
            }
            Ok(())
        })?;
        chamfered
    } else {
        snapshot
    };
    for planned in &tools {
        let Some(left) = boolean(out, tool(planned)?, BooleanOp::Subtract)? else {
            return Ok(None);
        };
        out = left;
    }
    if solids_and_shells(&out)? != whole {
        return Ok(None);
    }
    let made = with_body("tangent_end", &out, |k, b| {
        let faces: Vec<_> = b.face_list().iter().copied().enumerate().collect();
        let cut: Vec<_> = faces
            .iter()
            .copied()
            .filter(|&(_, f)| marked(b, f, RUN_OUT_MADE_ID).is_some())
            .collect();
        // one face an edge, the chamfer's own: any other is a side of a tool in the part
        if cut.len() != tools.len() {
            return Ok(Ok(None));
        }
        let tolerance = b.tolerance();
        for planned in &tools {
            let mut held = false;
            for &(_, f) in &cut {
                let mut on = true;
                for p in planned.on_chamfer {
                    on = on && point_on_face(k, b, f, p, tolerance)?.is_some();
                }
                // (and the chamfer has its size all along the edge, not only there)
                held |= on && planned.keeps_its_size(k, b, f)?;
            }
            if !held {
                return Ok(Ok(None));
            }
        }
        let mut made: Vec<usize> = cut.into_iter().map(|(i, _)| i).collect();
        for (i, f) in faces {
            for id in [RUN_OUT_MADE_ID, TURN_MADE_ID] {
                while let Some(h) = marked(b, f, id) {
                    b.remove_attribute(EntityRef::Face(f), h)?;
                    if !made.contains(&i) {
                        made.push(i);
                    }
                }
            }
        }
        made.sort_unstable();
        if let Err(e) = done(k, b, expect, contract)? {
            return Ok(Err(e));
        }
        Ok(Ok::<_, Error>(Some(made)))
    })??;
    let Some(made) = made else {
        return Ok(None);
    };
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}
