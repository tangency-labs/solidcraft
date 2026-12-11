use super::{Edge, Stage, Task, invalid, memory, target_key};
use crate::job::{self, RaytraceOptions};

impl Task {
    pub(super) fn step_corner_init(&mut self) -> job::Result<()> {
        let count = self.faces.len().checked_mul(3).ok_or_else(memory)?;
        if self.i == count {
            self.stage = Stage::CornerEdges;
            self.i = 0;
            self.vertex = 0;
            return Ok(());
        }
        if let Some(parent) = self.parents.get_mut(self.i) {
            *parent = self.i;
        } else {
            self.parents.push(self.i);
        }
        if let Some(rank) = self.ranks.get_mut(self.i) {
            *rank = 0;
        } else {
            self.ranks.push(0);
        }
        self.i += 1;
        Ok(())
    }

    pub(super) fn step_corner_edges(&mut self, options: &RaytraceOptions) -> job::Result<()> {
        let Some(a) = self.edges.get(self.i).copied() else {
            self.stage = Stage::CornerRecords;
            self.i = 0;
            return Ok(());
        };
        let Some(b) = self.edges.get(self.i + 1).copied().filter(|b| (a.medium, a.a, a.b) == (b.medium, b.a, b.b)) else {
            // Sheet boundary edges have one face and do not join two
            // corner records. Closed-edge completeness was proved above.
            self.i += 1;
            self.vertex = 0;
            return Ok(());
        };
        let coordinate = if self.vertex == 0 { a.a } else { a.b };
        let corner = |edge: Edge| -> job::Result<usize> {
            let face = self.faces.get(edge.face).ok_or_else(|| invalid("CPU glass corner face"))?;
            let mut local = None;
            for (index, p) in face.p.into_iter().enumerate() {
                if target_key(p, face.medium, options)? == coordinate {
                    local = Some(index);
                    break;
                }
            }
            let local = local.ok_or_else(|| invalid("CPU glass corner endpoint"))?;
            edge.face.checked_mul(3).and_then(|n| n.checked_add(local)).ok_or_else(memory)
        };
        let ra = self.root(corner(a)?)?;
        let rb = self.root(corner(b)?)?;
        self.join(ra, rb)?;
        self.vertex += 1;
        if self.vertex == 2 {
            self.vertex = 0;
            self.i += 2;
        }
        Ok(())
    }

    pub(super) fn step_corner_records(&mut self, options: &RaytraceOptions) -> job::Result<()> {
        let Some(face) = self.faces.get(self.i / 3).copied() else {
            self.vertex_sort = true;
            self.width = 1;
            self.begin = 0;
            self.out = 0;
            self.stage = Stage::Sort;
            return Ok(());
        };
        let coordinate = target_key(*face.p.get(self.i % 3).ok_or_else(|| invalid("CPU glass corner position"))?, face.medium, options)?;
        *self.edges.get_mut(self.i).ok_or_else(|| invalid("CPU glass corner record"))? =
            Edge { medium: face.medium, a: coordinate, b: [0; 3], face: self.i, forward: false };
        self.i += 1;
        Ok(())
    }

    pub(super) fn step_vertex_links(&mut self) -> job::Result<()> {
        let Some(a) = self.edges.get(self.i).copied() else {
            self.contact_index = Some(crate::optical_boundary::ContactIndex::new(self.faces.len())?);
            self.stage = Stage::ContactBuild;
            self.pair = (0, 0);
            return Ok(());
        };
        if let Some(b) = self.i.checked_sub(1).and_then(|i| self.edges.get(i)).copied()
            && (a.medium, a.a) == (b.medium, b.a)
            && self.root(a.face)? != self.root(b.face)?
        {
            return Err(invalid(
                "CPU glass vertex link must be one connected cycle or sheet boundary path; pinched or touching fans are unsupported",
            ));
        }
        self.i += 1;
        Ok(())
    }
}
