//! The Browser's cached projection of one assembly's child rows.
use super::cache::ComponentRow;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::placement_order::Order;
use std::collections::HashMap;

/// A group can be the only row in the assembly. Two parts in different groups
/// cannot be reordered relative to each other.
pub(super) fn sortable(rows: &[ComponentRow]) -> bool {
    let mut seen = false;
    for row in rows {
        match row {
            ComponentRow::Placement(_) if seen => return true,
            ComponentRow::Placement(_) => seen = true,
            ComponentRow::Group(group) if group.count >= 2 && sortable(&group.rows) => return true,
            ComponentRow::Group(_) => {}
        }
    }
    false
}

/// The saved rows and drag targets stay in place. A design edit invalidates
/// this cache with its placement node, including any folders that changed.
#[derive(Default)]
pub(super) struct View {
    sorted: Option<Box<Indices>>,
}

struct Indices {
    order: Order,
    // Each slot is local to its own list. None means this assembly's loose rows.
    levels: HashMap<Option<ObjectId>, Slots>,
}

struct Slots {
    ascending: Vec<usize>,
    descending: Vec<usize>,
}

impl Indices {
    fn collect(&mut self, rows: &[ComponentRow], holder: Option<ObjectId>, label: &mut impl FnMut(u64) -> Option<String>) -> Option<()> {
        let mut keys = Vec::new();
        for (slot, row) in rows.iter().enumerate() {
            match row {
                ComponentRow::Group(group) => {
                    if group.count >= 2 {
                        self.collect(&group.rows, Some(group.id), label)?;
                    }
                }
                ComponentRow::Placement(path) => {
                    let mut name = label(*path.last()?)?;
                    name.make_ascii_lowercase();
                    keys.push((name, slot));
                }
            }
        }
        if keys.len() >= 2 {
            keys.sort_by(|a, b| a.0.cmp(&b.0));
            let ascending = keys.iter().map(|(_, slot)| *slot).collect();
            // Reverse runs so equal names retain their manual order.
            let mut descending = Vec::with_capacity(keys.len());
            for run in keys.chunk_by(|a, b| a.0 == b.0).rev() {
                descending.extend(run.iter().map(|(_, slot)| *slot));
            }
            self.levels.insert(holder, Slots { ascending, descending });
        }
        Some(())
    }
}

impl View {
    pub(super) fn prepare(&mut self, rows: &[ComponentRow], order: Order, mut label: impl FnMut(u64) -> Option<String>) {
        if order == Order::Manual {
            self.sorted = None;
        } else if let Some(indices) = &mut self.sorted {
            indices.order = order;
        } else {
            let mut indices = Box::new(Indices { order, levels: HashMap::new() });
            if indices.collect(rows, None, &mut label).is_some() {
                self.sorted = Some(indices);
            }
        }
    }

    pub(super) fn rows<'a>(&'a self, rows: &'a [ComponentRow], holder: Option<ObjectId>) -> impl Iterator<Item = &'a ComponentRow> {
        let slots = self.sorted.as_ref().and_then(|indices| {
            let level = indices.levels.get(&holder)?;
            Some(if indices.order == Order::Descending { &level.descending } else { &level.ascending })
        });
        let mut sorted = slots.into_iter().flatten();
        rows.iter().map(move |row| match row {
            ComponentRow::Group(_) => row,
            ComponentRow::Placement(_) => sorted.next().and_then(|&i| rows.get(i)).unwrap_or(row),
        })
    }
}

/// The item occupying the target slot in the manual order of this folder.
pub(super) fn drop_target(slot: &ComponentRow, occurrence: u64) -> u64 {
    match slot {
        ComponentRow::Placement(path) => path.last().copied().unwrap_or(occurrence),
        ComponentRow::Group(_) => occurrence,
    }
}
