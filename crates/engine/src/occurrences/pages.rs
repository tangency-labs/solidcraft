//! Read one page of the committed assembly. The design's placement index holds definitions,
//! not expanded paths. A cursor only records where to continue inside those definitions.
use super::{PlacementIndex, Session};
use crate::schema::component::{PlacedComponent, PlacementCursor, PlacementPage, PlacementPageParams};
use solidcraft_doc::{Document, IDENTITY, MAX_PLACEMENT_DEPTH, Mat, Occurrence, mat_mul};

/// Keep space for the path (up to 64 ids), the matrix and the JSON value and encoded reply.
/// Budget at most 1/32 of reported headroom for this reply, with a small page on hosts that
/// cannot report it. These are targets for a page, not a bound on the size of the assembly.
fn page_size(limit: usize, available: Option<u64>) -> Result<usize, &'static str> {
    const ROW_BYTES: u64 = 8 << 10;
    let rows = available.map_or(256, |bytes| bytes / 32 / ROW_BYTES).min(4096) as usize;
    if rows == 0 {
        return Err("not enough memory for one placement, try again with the same cursor when more memory is free");
    }
    Ok(rows.min(limit))
}

/// Every sibling is listed before going inside the last sibling first, as in
/// Document::placements. While inside a child, descend is its slot in the parent's list.
struct Level {
    component: u64,
    world: Mat,
    emit: usize,
    descend: usize,
}

impl PlacementIndex {
    fn child_ids(&self, component: u64) -> &[u64] {
        self.children.get(&component).map_or(&[], Vec::as_slice)
    }

    fn page_child(&self, parent: u64, slot: usize) -> Result<&Occurrence, &'static str> {
        let id = self.child_ids(parent).get(slot).ok_or("invalid placement cursor")?;
        self.by_parent_id
            .get(&(parent, *id))
            .and_then(|&i| self.doc.occurrences.get(i))
            .filter(|o| self.components.contains(&o.component))
            .ok_or("missing component in the assembly")
    }

    fn child_frame(&self, parent: &Mat, path: &mut Vec<u64>, child: &Occurrence) -> Result<Mat, &'static str> {
        if path.len() >= MAX_PLACEMENT_DEPTH || path.contains(&child.id) {
            return Err("assembly contains a cycle or goes beyond the placement depth limit");
        }
        path.push(child.id);
        let local = Document::posed_local_among(&self.doc.assembly.poses, path, child);
        let world = mat_mul(parent, &local);
        if !world.iter().flatten().all(|x| x.is_finite()) {
            return Err("non-finite placement in the assembly");
        }
        Ok(world)
    }

    fn read_placements(
        &self,
        design: craft_plugin::DesignToken,
        cursor: Option<PlacementCursor>,
        size: usize,
    ) -> Result<PlacementPage, &'static str> {
        let mut levels = Vec::new();
        let mut path = Vec::new();
        let (mut component, mut world, mut emit) = (0, IDENTITY, 0);
        // Replay only the ancestors of the next placement, never the preceding pages.
        if let Some(cursor) = cursor {
            let (&first, ancestors) = cursor.slots.split_last().ok_or("invalid placement cursor")?;
            for &slot in ancestors {
                let child = self.page_child(component, slot)?;
                levels.push(Level { component, world, emit: self.child_ids(component).len(), descend: slot });
                world = self.child_frame(&world, &mut path, child)?;
                component = child.component;
            }
            self.page_child(component, first)?;
            emit = first;
        }
        levels.push(Level { component, world, emit, descend: self.child_ids(component).len() });
        let mut placements = Vec::new();
        placements.try_reserve_exact(size).map_err(|_| "could not reserve a page, try a smaller limit")?;
        let mut next = None;
        while let Some(level) = levels.last_mut() {
            let children = self.child_ids(level.component);
            if level.emit < children.len() {
                let child = self.page_child(level.component, level.emit)?;
                let world = self.child_frame(&level.world, &mut path, child)?;
                if placements.len() == size {
                    // Only issue a cursor for a row that we can actually read.
                    let first = level.emit;
                    let mut slots: Vec<_> = levels.iter().take(path.len() - 1).map(|l| l.descend).collect();
                    slots.push(first);
                    next = Some(PlacementCursor { design, slots });
                    break;
                }
                level.emit += 1;
                placements.push(PlacedComponent { component: child.component, path: path.clone(), world });
                path.pop();
            } else if level.descend > 0 {
                level.descend -= 1;
                let child = self.page_child(level.component, level.descend)?;
                let count = self.child_ids(child.component).len();
                if count > 0 {
                    let world = self.child_frame(&level.world, &mut path, child)?;
                    levels.push(Level { component: child.component, world, emit: 0, descend: count });
                }
            } else {
                levels.pop();
                path.pop();
            }
        }
        Ok(PlacementPage { placements, next, param_warnings: Vec::new() })
    }
}

impl Session {
    pub(crate) fn placement_page(&self, params: PlacementPageParams) -> Result<PlacementPage, &'static str> {
        let design = self.design_token();
        if let Some(cursor) = &params.cursor {
            if cursor.design != design {
                return Err("the design changed, start again without a cursor");
            }
            if cursor.slots.is_empty() || cursor.slots.len() > MAX_PLACEMENT_DEPTH {
                return Err("invalid placement cursor");
            }
        }
        let available = solidcraft_kernel::available_memory_bytes();
        let size = page_size(params.limit.map_or(1024, |n| n.get()), available)?;
        if let Some(free) = available {
            let model = self.model.state();
            let cached = self.placement_index_cache.lock().map_err(|_| "placement index unavailable")?;
            if !cached.as_ref().is_some_and(|index| index.matches(self, &model)) {
                // The first page can also build the shared index. Allow for its two occurrence
                // maps, child lists, component set and body names before reserving a reply.
                let entries = self.doc.occurrences.len().saturating_add(self.doc.components.len()).saturating_add(model.bodies.len());
                let estimate = model.bodies.iter().fold(entries.saturating_mul(256), |n, b| n.saturating_add(b.name.len()));
                if estimate as u64 > free / 4 {
                    return Err("not enough memory for the placement index, try again when more memory is free");
                }
            }
        }
        let guard = self.placement_index().ok_or("placement index unavailable")?;
        let index = guard.as_ref().ok_or("placement index unavailable")?;
        index.read_placements(design, params.cursor, size)
    }
}
