use super::{Edge, Stage, Task, invalid, memory, target_key};
use crate::job::{self, DielectricBoundary, RaytraceOptions};

impl Task {
    pub(super) fn step_edges(&mut self, options: &RaytraceOptions) -> job::Result<()> {
        if let Some(face) = self.faces.get(self.i) {
            for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                let a = target_key(face.p[a], face.medium, options)?;
                let b = target_key(face.p[b], face.medium, options)?;
                if a == b {
                    return Err(invalid("CPU glass collapsed edge"));
                }
                self.edges.push(Edge { medium: face.medium, a: a.min(b), b: a.max(b), face: self.i, forward: a < b });
                self.scratch.push(Edge::default());
            }
            self.i += 1;
        } else {
            self.stage = Stage::Sort;
            self.begin = 0;
            self.out = 0;
        }
        Ok(())
    }

    pub(super) fn step_sort(&mut self) -> job::Result<()> {
        if self.width >= self.edges.len() {
            self.stage = if self.vertex_sort { Stage::VertexLinks } else { Stage::Pairs };
            self.i = 0;
            return Ok(());
        }
        if self.out == self.begin {
            self.left = self.begin;
            self.right = (self.begin + self.width).min(self.edges.len());
            self.end = (self.right + self.width).min(self.edges.len());
        }
        let middle = (self.begin + self.width).min(self.edges.len());
        let take_left = self.left < middle && (self.right >= self.end || self.edges.get(self.left) <= self.edges.get(self.right));
        let at = if take_left {
            let n = self.left;
            self.left += 1;
            n
        } else {
            let n = self.right;
            self.right += 1;
            n
        };
        let value = *self.edges.get(at).ok_or_else(|| invalid("CPU glass merge input"))?;
        *self.scratch.get_mut(self.out).ok_or_else(|| invalid("CPU glass merge output"))? = value;
        self.out += 1;
        if self.out == self.end {
            self.begin = self.end;
            if self.begin == self.edges.len() {
                std::mem::swap(&mut self.edges, &mut self.scratch);
                self.width = self.width.checked_mul(2).ok_or_else(memory)?;
                self.begin = 0;
                self.out = 0;
            }
        }
        Ok(())
    }

    pub(super) fn step_pairs(&mut self, options: &RaytraceOptions) -> job::Result<()> {
        let Some(a) = self.edges.get(self.i).copied() else {
            self.stage = Stage::Connected;
            self.i = 0;
            return Ok(());
        };
        let group = |x: Edge| (x.medium, x.a, x.b);
        let Some(b) = self.edges.get(self.i + 1).copied().filter(|b| group(a) == group(*b)) else {
            if options.dielectrics.get(a.medium).is_some_and(|input| input.boundary == DielectricBoundary::ThinSheet) {
                self.i += 1;
                return Ok(());
            }
            return Err(invalid("CPU glass requires closed edges"));
        };
        if a.forward == b.forward || self.edges.get(self.i + 2).is_some_and(|x| group(*x) == group(a)) {
            return Err(invalid("CPU glass requires at most two oppositely wound faces per edge; closed boundaries require exactly two"));
        }
        let ra = self.root(a.face)?;
        let rb = self.root(b.face)?;
        self.join(ra, rb)?;
        self.i += 2;
        Ok(())
    }

    pub(super) fn step_connected(&mut self) -> job::Result<()> {
        if let Some(face) = self.faces.get(self.i) {
            let region = self.regions.get(face.medium).ok_or_else(|| invalid("CPU glass region missing"))?;
            if self.root(self.i)? != self.root(region.begin)? {
                return Err(invalid("each CPU glass body must contain one edge-connected boundary"));
            }
            self.i += 1;
        } else {
            self.stage = Stage::CornerInit;
            self.i = 0;
        }
        Ok(())
    }
}
