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

/// Split digits once per label, not once per comparison. The marker sorts between
/// punctuation on either side of '0'..='9'. For each run, compare the number of
/// significant digits first, then the digits themselves, even for very long runs.
fn name_key(label: &str) -> Vec<u8> {
    let lower = label.to_lowercase();
    let mut rest = lower.as_bytes();
    let Some(first) = rest.iter().position(u8::is_ascii_digit) else { return lower.into_bytes() };
    let mut key = Vec::with_capacity(rest.len() + 1 + size_of::<usize>());
    key.extend_from_slice(&rest[..first]);
    rest = &rest[first..];
    while let Some(&c) = rest.first() {
        if !c.is_ascii_digit() {
            key.push(c);
            rest = &rest[1..];
            continue;
        }
        let end = rest.iter().position(|b| !b.is_ascii_digit()).unwrap_or(rest.len());
        let start = rest[..end].iter().position(|&b| b != b'0').unwrap_or(end);
        key.push(b'0');
        key.extend_from_slice(&(end - start).to_be_bytes());
        key.extend_from_slice(&rest[start..end]);
        rest = &rest[end..];
    }
    key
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
                    let name = name_key(&label(*path.last()?)?);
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
    pub(super) fn by_name(&self) -> bool {
        self.sorted.is_some()
    }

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
