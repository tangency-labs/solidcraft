//! Unfiltered counts and name pages in the order of `Document::placements`. Count each
//! definition once, then skip whole branches before the page, without placing geometry.

use std::collections::HashMap;

use solidcraft_doc::{Document, MAX_PLACEMENT_DEPTH, MAX_PLACEMENTS, ModelBody, ModelState, Occurrence, WorldNames};

use super::{BodyCount, BodyName, BodyNames, Measured, placements_left_out};

#[derive(Default)]
struct Group<'a> {
    bodies: Vec<&'a ModelBody>,
    children: Vec<&'a Occurrence>,
}

type Groups<'a> = HashMap<u64, Group<'a>>;

#[derive(Clone, Copy, Default)]
struct Size {
    bodies: usize,
    height: usize,
    placements: usize,
    last_group: usize,
}

/// The walk places children of a parent at the depth limit but never expands those children.
/// Check height on reuse too: the same definition can occur at different depths. The depth
/// bound stops cycles, and a count that cannot fit takes the bounded walk as well.
fn size(groups: &Groups<'_>, sizes: &mut HashMap<u64, Size>, component: u64, room: usize) -> Option<Size> {
    if let Some(&known) = sizes.get(&component) {
        return (known.height <= room).then_some(known);
    }
    let group = groups.get(&component)?;
    let mut total = Size { bodies: group.bodies.len(), placements: 1, ..Size::default() };
    for child in &group.children {
        let sub = size(groups, sizes, child.component, room.checked_sub(1)?)?;
        total.bodies = total.bodies.checked_add(sub.bodies)?;
        total.height = total.height.max(sub.height + 1);
        total.placements = total.placements.saturating_add(sub.placements);
        // Siblings expand last to first. The first child with descendants supplies the final
        // sibling group, or this parent's children are that group.
        if total.last_group == 0 {
            total.last_group = sub.last_group;
        }
    }
    if total.last_group == 0 {
        total.last_group = group.children.len();
    }
    sizes.insert(component, total);
    Some(total)
}

struct Page<'a> {
    names: WorldNames<'a>,
    skip: usize,
    limit: usize,
    bytes_left: usize,
    rows: Vec<BodyName>,
}

impl Page<'_> {
    fn full(&self) -> bool {
        self.rows.len() >= self.limit || self.bytes_left == 0
    }

    fn append(&mut self, component: u64, group: &Group<'_>, path: &[u64]) {
        let skip = self.skip.min(group.bodies.len());
        self.skip -= skip;
        for body in group.bodies.iter().skip(skip) {
            if self.full() {
                break;
            }
            let name = self.names.name(&body.name, component, path);
            let definition = body.definition_name().to_string();
            // Keep the last row even if it alone reaches the budget, so a page always advances.
            self.bytes_left = self.bytes_left.saturating_sub(name.len()).saturating_sub(definition.len());
            self.rows.push(BodyName { name, definition });
        }
    }

    fn descendants(&mut self, groups: &Groups<'_>, sizes: &HashMap<u64, Size>, group: &Group<'_>, path: &mut Vec<u64>) {
        // The placement walk emits every sibling before descending into any of them.
        for child in &group.children {
            if self.full() {
                return;
            }
            if let Some(next) = groups.get(&child.component) {
                path.push(child.id);
                self.append(child.component, next, path);
                path.pop();
            }
        }
        for child in group.children.iter().rev() {
            if self.full() {
                return;
            }
            let (Some(next), Some(total)) = (groups.get(&child.component), sizes.get(&child.component)) else { continue };
            let remaining = total.bodies - next.bodies.len();
            if self.skip >= remaining {
                self.skip -= remaining;
                continue;
            }
            path.push(child.id);
            self.descendants(groups, sizes, next, path);
            path.pop();
        }
    }
}

/// `None` asks for the count alone. `Some` is a positive, explicitly requested name page.
pub(super) fn measure(doc: &Document, state: &ModelState, limit: Option<usize>, offset: usize) -> Measured {
    let mut groups = Groups::default();
    groups.entry(0).or_default();
    for (body, owner) in state.bodies.iter().zip(doc.model_body_components(state)) {
        groups.entry(owner).or_default().bodies.push(body);
    }
    for child in doc.active_occurrences() {
        groups.entry(child.parent).or_default().children.push(child);
        groups.entry(child.component).or_default();
    }
    let mut sizes = HashMap::new();
    let total = size(&groups, &mut sizes, 0, MAX_PLACEMENT_DEPTH + 1);
    let mut warnings = Vec::new();
    // An arbitrarily large limit must not materialize the whole expanded assembly. Keep
    // ordinary pages unchanged, and bound both rows and name bytes for larger lists.
    let large = total.is_none_or(|t| t.bodies > MAX_PLACEMENTS);
    let mut page = limit.filter(|_| total.is_none_or(|t| offset < t.bodies)).map(|requested| Page {
        names: WorldNames::new(doc, state),
        skip: offset,
        limit: requested.min(MAX_PLACEMENTS),
        bytes_left: if large { 8 << 20 } else { usize::MAX },
        rows: Vec::new(),
    });
    let body_count = if let Some(total) = total {
        // The world checks its budget before each sibling group, not between siblings.
        if total.placements.saturating_sub(total.last_group) > MAX_PLACEMENTS {
            warnings.push(format!(
                "this count covers the whole assembly; geometry measurements can omit bodies beyond the {MAX_PLACEMENTS} placement limit"
            ));
        }
        if let (Some(page), Some(root)) = (&mut page, groups.get(&0)) {
            page.append(0, root, &[]);
            page.descendants(&groups, &sizes, root, &mut Vec::new());
        }
        total.bodies
    } else {
        // Match the partial result and warning of geometry measurements on an over-deep, cyclic
        // or uncountable design. No geometry needs to be copied here either.
        warnings.push(placements_left_out());
        let mut count = 0usize;
        for (component, path, _) in doc.placements() {
            if let Some(group) = groups.get(&component) {
                count = count.saturating_add(group.bodies.len());
                if let Some(page) = &mut page {
                    page.append(component, group, &path);
                }
            }
        }
        count
    };
    let Some(requested) = limit else { return Measured::Count(BodyCount { body_count, warnings }) };
    let bodies = page.map(|page| page.rows).unwrap_or_default();
    let next = offset.saturating_add(bodies.len());
    let truncated = next < body_count;
    if truncated && bodies.len() < requested {
        warnings.push(format!("the name page was shortened to limit memory use; continue with offset {next}"));
    }
    Measured::Names(BodyNames { body_count, bodies, offset: Some(offset), truncated: Some(truncated), warnings })
}
