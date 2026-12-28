//! An expanded geometry pick list indexes the original picks. Its labels are evaluated only for visible rows.
use super::{Dialog, Kind, Sel, SelInput, Session};
use crate::{
    dialogs_frame::{PathRow, path_entries},
    selection,
};
use solidcraft_engine::{doc::ModelState, pick_pieces::Grouping};
use std::sync::{Arc, Weak};

#[derive(Debug)]
enum Rows {
    Ordinary(Vec<usize>),
    Path(Vec<PathRow>),
}

/// One entry per dialog, replaced when the displayed input, its picks, or the world used for grouping changes.
#[derive(Debug)]
pub(super) struct Listing {
    slot: usize,
    ordered: bool,
    places: bool,
    inputs: Vec<Sel>,
    world: Weak<ModelState>,
    rows: Rows,
}

impl Listing {
    pub(super) fn get(d: &Dialog, s: &Session, slot: usize, input: &SelInput) -> Arc<Self> {
        let frame = slot == 0 && matches!(d.kind, Kind::Frame(_));
        let world = (!frame && input.items.iter().any(|item| matches!(item, Sel::Edge { .. } | Sel::Face { .. })))
            .then(|| s.world_state().unwrap_or_default());
        let world_id = world.as_ref().map(Arc::downgrade).unwrap_or_default();
        if let Ok(cache) = d.pick_listing.try_borrow()
            && let Some(list) = cache.as_ref()
            && list.slot == slot
            && list.ordered == input.ordered_points
            && list.places == input.places
            && frame == matches!(list.rows, Rows::Path(_))
            && list.world.ptr_eq(&world_id)
            && list.inputs == input.items
        {
            return list.clone();
        }
        let rows = if frame {
            Rows::Path(path_entries(&input.items))
        } else {
            let mut rows = indices(input, world.as_deref());
            // The bodies a pattern leaves out for now come first, where they are seen (#37850).
            if slot == 0 && !d.left_out_bodies.is_empty() {
                let there = |index: &usize| !matches!(input.items.get(*index), Some(Sel::Body { name }) if d.left_out_bodies.contains_key(name));
                rows.sort_by_key(there);
            }
            Rows::Ordinary(rows)
        };
        let list = Arc::new(Self { slot, ordered: input.ordered_points, places: input.places, inputs: input.items.clone(), world: world_id, rows });
        if let Ok(mut cache) = d.pick_listing.try_borrow_mut() {
            *cache = Some(list.clone());
        }
        list
    }
    pub(super) fn len(&self) -> usize {
        match &self.rows {
            Rows::Path(v) => v.len(),
            Rows::Ordinary(v) => v.len(),
        }
    }
    pub(super) fn item<'a>(&self, row: usize, input: &'a [Sel]) -> Option<&'a Sel> {
        let index = match &self.rows {
            Rows::Path(v) => v.get(row)?.first(),
            Rows::Ordinary(v) => *v.get(row)?,
        };
        input.get(index)
    }
    pub(super) fn label(&self, row: usize, input: &[Sel], label: impl Fn(&Sel) -> String) -> String {
        match &self.rows {
            Rows::Path(v) => v.get(row).map(|entry| entry.label(|index| input.get(index).map(&label).unwrap_or_default())).unwrap_or_default(),
            Rows::Ordinary(v) => v.get(row).and_then(|&index| input.get(index)).map(label).unwrap_or_default(),
        }
    }
}

fn indices(input: &SelInput, world: Option<&ModelState>) -> Vec<usize> {
    let mut rows = Vec::new();
    let mut shown = selection::ItemSet::default();
    let mut places = std::collections::HashMap::<(&str, usize), Vec<&Sel>>::new();
    // each body's whole-edge table read once for the list, not once per edge (#30729 review)
    let mut grouping = Grouping::default();
    for (index, item) in input.items.iter().enumerate() {
        if input.places
            && let Sel::Face { body, index: face, .. } = item
        {
            let on_face = places.entry((body, *face)).or_default();
            if !on_face.iter().any(|other| selection::same_pick(true, other, item)) {
                on_face.push(item);
                rows.push(index);
            }
        } else if input.ordered_points || !shown.contains(item) {
            if !input.ordered_points {
                if let Some(world) = world
                    && matches!(item, Sel::Face { .. } | Sel::Edge { .. })
                {
                    for piece in grouping.group(world, item) {
                        shown.insert(&piece);
                    }
                } else {
                    shown.insert(item);
                }
            }
            rows.push(index);
        }
    }
    rows
}
