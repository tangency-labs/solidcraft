//! Select Every Nth Item (`select.every_nth`, #18111): of the items selected, keep every second,
//! third or n-th, or the ones at given places. Faces or edges of one body that follow each other in
//! a ring or a row are counted along it, whatever order they were picked in; any other selection
//! is counted in the order it was picked. It changes nothing but the selection.

use serde_json::Value;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::select::{EveryNthParams, EveryNthResult, SelectionOrder};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Sel, Session};

const CMD: &str = "select.every_nth";

const CONTRACT: TypedContract<EveryNthParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("select.every_nth", "Select Every Nth Item", crate::checked!("select.every_nth", select))
    .icon("select")
    .noundo()
    .contract(&CONTRACT)
    .output(output_schema_for::<EveryNthResult>)
    .params(
        "step?: 2 or more (default 2), start?: the place counting starts at, 1 (the default) for the first item, reverse?: bool | \
         items: [places, from 1] instead of step and start → keeps those of the selected items and deselects the rest. Three or more faces, \
         or edges, of one body that follow each other in a ring or a row are counted along it: a ring from the item picked first, towards \
         the one beside it picked earlier (`reverse`: the other way round); a row from the end picked earlier. Anything else counts in the \
         order it was picked. → selected (how many), of (how many there were), order: ring | row | picked. Not an undo step",
    )];

fn select(s: &mut Session, p: &Value) -> Result<Value> {
    let request: EveryNthParams = crate::schema::read(CMD, p)?;
    let items = s.selected_items()?;
    let of = items.len();
    if of < 2 {
        return Err(bad(CMD, "select two or more items first"));
    }
    let there = |place: usize| (1..=of).contains(&place);
    let refuse = |place: usize| bad(CMD, format!("there is no item {place}: {of} are selected"));
    let kept: Vec<usize> = match (&request.items, request.step, request.start) {
        (Some(places), None, None) => {
            if places.is_empty() {
                return Err(bad(CMD, "`items` must list one place or more"));
            }
            if let Some(place) = places.iter().find(|place| !there(**place)) {
                return Err(refuse(*place));
            }
            (1..=of).filter(|place| places.contains(place)).collect()
        }
        (Some(_), ..) => return Err(bad(CMD, "give `items`, or `step` and `start`")),
        (None, step, start) => {
            let (step, start) = (step.unwrap_or(2), start.unwrap_or(1));
            if step < 2 {
                return Err(bad(CMD, "`step` must be 2 or more"));
            }
            if !there(start) {
                return Err(refuse(start));
            }
            (start..=of).step_by(step).collect()
        }
    };
    let (order, mut along) = counted(s, &items)?;
    if request.reverse.unwrap_or(false) {
        along.reverse();
        if order == SelectionOrder::Ring {
            // The other way round, still from the same item.
            along.rotate_right(1);
        }
    }
    let selection: Vec<Sel> = kept.iter().filter_map(|place| items.get(*along.get(place - 1)?).cloned()).collect();
    s.selection_all_bodies = false;
    s.selection = selection;
    s.refresh_display();
    let reply = EveryNthResult { selected: s.selection.len(), of, order, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(format!("{CMD}: {e}")))
}

/// How `items` are counted, and their indices in that order.
fn counted(s: &Session, items: &[Sel]) -> Result<(SelectionOrder, Vec<usize>)> {
    let picked = || (SelectionOrder::Picked, (0..items.len()).collect());
    let Some((body, face, indices)) = of_one_body(items) else { return Ok(picked()) };
    let state = s.world_state()?;
    let Some(body) = state.body(body) else { return Ok(picked()) };
    let topology = body.body.topology();
    // Which selected items meet: faces over an edge, edges at a corner.
    let groups: Vec<Vec<usize>> = if face {
        (0..topology.edge_count()).map(|e| topology.edge_faces(e)).collect()
    } else {
        let mut corners = vec![Vec::new(); topology.vertex_count()];
        for edge in &indices {
            for vertex in topology.edge_vertices(*edge).into_iter().flatten() {
                if let Some(corner) = corners.get_mut(vertex as usize) {
                    corner.push(*edge);
                }
            }
        }
        corners
    };
    let mut place = std::collections::BTreeMap::new();
    for (at, index) in indices.iter().enumerate() {
        // One face picked at two points is two items, and neither has a place of its own in a ring.
        if place.insert(*index, at).is_some() {
            return Ok(picked());
        }
    }
    let mut beside: Vec<Vec<usize>> = vec![Vec::new(); items.len()];
    for group in groups {
        let mut here: Vec<usize> = group.iter().filter_map(|index| place.get(index).copied()).collect();
        here.sort_unstable();
        here.dedup();
        for a in &here {
            for b in here.iter().filter(|b| *b != a) {
                if let Some(neighbours) = beside.get_mut(*a)
                    && !neighbours.contains(b)
                {
                    neighbours.push(*b);
                }
            }
        }
    }
    Ok(along(beside).unwrap_or_else(picked))
}

/// The body `item` is a face of (`true`), or an edge of, and its index there.
fn part(item: &Sel) -> Option<(&str, bool, usize)> {
    match item {
        Sel::Face { body, index, .. } => Some((body, true, *index)),
        Sel::Edge { body, index, .. } => Some((body, false, *index)),
        _ => None,
    }
}

/// The body all of `items` are faces of (`true`), or edges of, and their indices in it.
fn of_one_body(items: &[Sel]) -> Option<(&str, bool, Vec<usize>)> {
    let (body, face, _) = part(items.first()?)?;
    let indices: Option<Vec<usize>> = items.iter().map(|item| part(item).filter(|(b, f, _)| *b == body && *f == face).map(|(.., i)| i)).collect();
    Some((body, face, indices?))
}

/// The items in the order they follow each other, when each is beside one or two others and they
/// make one ring or one row. `beside` lists each item's neighbours; items are numbered as picked.
fn along(mut beside: Vec<Vec<usize>>) -> Option<(SelectionOrder, Vec<usize>)> {
    if beside.len() < 3 || beside.iter().any(|n| !(1..=2).contains(&n.len())) {
        return None;
    }
    for neighbours in &mut beside {
        neighbours.sort_unstable();
    }
    let end = beside.iter().position(|n| n.len() == 1);
    let order = if end.is_some() { SelectionOrder::Row } else { SelectionOrder::Ring };
    let mut found = vec![end.unwrap_or(0)];
    let mut last = None;
    while let Some(at) = found.last().copied() {
        let next = beside.get(at)?.iter().copied().find(|n| Some(*n) != last && Some(n) != found.first());
        last = Some(at);
        match next {
            Some(next) => found.push(next),
            None => break,
        }
    }
    // Two rings side by side are no one order.
    (found.len() == beside.len()).then_some((order, found))
}
