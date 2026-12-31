//! One triangle split at points and along lines, all in its plane.

use super::{edges, seen, undirected, CombineError, Edge, HashMap, HashSet, Points, Tri, VecDeque};

/// Why a triangle was not split.
pub(super) enum Trouble {
    /// Two of the lines cross where there is no point, or two of the points are one.
    Crossing,
    Error(CombineError),
}

impl From<CombineError> for Trouble {
    fn from(error: CombineError) -> Self {
        Self::Error(error)
    }
}

type Result<T> = std::result::Result<T, Trouble>;

const LOST: Trouble = Trouble::Error(CombineError::Internal);

struct Patch<'a> {
    points: &'a Points,
    axis: usize,
    sign: i8,
    triangles: Vec<Tri>,
    /// The triangle to the left of each edge.
    left: HashMap<Edge, usize>,
    /// The edges that are pieces of a line.
    fixed: HashSet<Edge>,
}

/// The pieces of the triangle `t`, seen along the axis and with the turn of `view`, whose corners
/// are its own and `ids`, with the `lines` between them among the edges. Second, the edges that
/// lie on those lines.
pub(super) fn split<'a>(
    points: &Points,
    t: Tri,
    (axis, sign): (usize, i8),
    ids: &std::collections::BTreeSet<u32>,
    lines: impl Iterator<Item = &'a Edge>,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<(Vec<Tri>, Vec<Edge>)> {
    let mut patch = Patch {
        points,
        axis,
        sign,
        triangles: Vec::new(),
        left: HashMap::new(),
        fixed: HashSet::new(),
    };
    patch.put(0, t);
    let mut last = 0;
    for (n, &id) in ids.iter().enumerate() {
        if n % 16 == 15 {
            super::stop(cancel)?;
        }
        last = patch.insert(id, last, cancel)?;
    }
    for (n, &[u, v]) in lines.enumerate() {
        if n % 16 == 15 {
            super::stop(cancel)?;
        }
        patch.draw(u, v, cancel)?;
    }
    let all: Vec<Edge> = patch.triangles.iter().flat_map(|&t| edges(t)).collect();
    patch.tidy(all, cancel)?;
    let mut fixed: Vec<Edge> = patch.fixed.into_iter().collect();
    fixed.sort_unstable();
    Ok((patch.triangles, fixed))
}

impl Patch<'_> {
    fn turn(&self, a: u32, b: u32, c: u32) -> Result<i8> {
        Ok(self.points.turn(a, b, c, self.axis)? * self.sign)
    }

    /// Make `t` the triangle at `slot`, which may be the next free one.
    fn put(&mut self, slot: usize, t: Tri) {
        if let Some(old) = self.triangles.get_mut(slot) {
            *old = t;
        } else {
            self.triangles.push(t);
        }
        for edge in edges(t) {
            self.left.insert(edge, slot);
        }
    }

    fn at(&self, slot: usize) -> Result<Tri> {
        self.triangles.get(slot).copied().ok_or(LOST)
    }

    /// The triangle left of an edge and its third corner.
    fn beside(&self, [u, v]: Edge) -> Option<(usize, u32)> {
        let slot = *self.left.get(&[u, v])?;
        let t = *self.triangles.get(slot)?;
        t.into_iter().find(|&x| x != u && x != v).map(|x| (slot, x))
    }

    /// The triangle `id` is in, looked for from `start` on.
    fn find(&self, id: u32, start: usize) -> Result<(usize, [i8; 3])> {
        let sides = |slot: usize| -> Result<[i8; 3]> {
            let [a, b, c] = self.at(slot)?;
            Ok([
                self.turn(a, b, id)?,
                self.turn(b, c, id)?,
                self.turn(c, a, id)?,
            ])
        };
        let mut slot = start;
        for step in 0..self.triangles.len().min(1000) {
            let found = sides(slot)?;
            if !found.contains(&-1) {
                self.points.spend(step)?;
                return Ok((slot, found));
            }
            let across = edges(self.at(slot)?);
            // Not always the same edge first, so that the walk does not go in a circle.
            let next = (0..3).map(|k| (k + step) % 3).find_map(|k| {
                let &[u, v] = across.get(k)?;
                (found.get(k) == Some(&-1)).then(|| self.left.get(&[v, u]).copied())?
            });
            match next {
                Some(next) => slot = next,
                None => break,
            }
        }
        self.points.spend(self.triangles.len())?;
        for slot in 0..self.triangles.len() {
            let found = sides(slot)?;
            if !found.contains(&-1) {
                return Ok((slot, found));
            }
        }
        Err(LOST)
    }

    fn insert(&mut self, id: u32, start: usize, cancel: &mut dyn FnMut() -> bool) -> Result<usize> {
        let (slot, sides) = self.find(id, start)?;
        let t = self.at(slot)?;
        if t.contains(&id) {
            return Ok(slot);
        }
        let on: Vec<usize> = (0..3).filter(|&k| sides.get(k) == Some(&0)).collect();
        match on.as_slice() {
            [] => {
                let [a, b, c] = t;
                self.put(slot, [a, b, id]);
                self.put(self.triangles.len(), [b, c, id]);
                self.put(self.triangles.len(), [c, a, id]);
                self.tidy(edges(t).to_vec(), cancel)?;
            }
            [k] => {
                let &[u, v] = edges(t).get(*k).ok_or(LOST)?;
                let halves = [self.beside([u, v]), self.beside([v, u])];
                let mut around = Vec::new();
                self.left.remove(&[u, v]);
                self.left.remove(&[v, u]);
                for ((u, v), half) in [(u, v), (v, u)].into_iter().zip(halves) {
                    if let Some((slot, x)) = half {
                        self.put(slot, [u, id, x]);
                        self.put(self.triangles.len(), [id, v, x]);
                        around.extend([[x, u], [v, x]]);
                    }
                }
                self.tidy(around, cancel)?;
            }
            _ => return Err(Trouble::Crossing),
        }
        Ok(slot)
    }

    /// Exchange the edge `u v` for the other diagonal of the two triangles beside it, where that
    /// one lies inside them. The new edge.
    fn flip(&mut self, [u, v]: Edge) -> Result<Option<Edge>> {
        let (Some((first, x)), Some((second, y))) = (self.beside([u, v]), self.beside([v, u]))
        else {
            return Ok(None);
        };
        if self.turn(u, y, x)? <= 0 || self.turn(y, v, x)? <= 0 {
            return Ok(None);
        }
        self.left.remove(&[u, v]);
        self.left.remove(&[v, u]);
        self.put(first, [u, y, x]);
        self.put(second, [y, v, x]);
        Ok(Some([x, y]))
    }

    /// Flip edges off the lines where that makes the triangles less thin. Nothing depends on it
    /// but their shape, so it reads the rounded coordinates and stops after a number of flips.
    fn tidy(&mut self, mut open: Vec<Edge>, cancel: &mut dyn FnMut() -> bool) -> Result<()> {
        let mut most = open.len().saturating_mul(8).max(64);
        self.points.spend(open.len())?;
        while let Some([u, v]) = open.pop() {
            if self.fixed.contains(&undirected([u, v])) {
                continue;
            }
            let (Some((_, x)), Some((_, y))) = (self.beside([u, v]), self.beside([v, u])) else {
                continue;
            };
            if !self.thin([u, v, x], y)? {
                continue;
            }
            if self.flip([u, v])?.is_some() {
                open.extend([[u, y], [y, v], [v, x], [x, u]]);
                most = most.saturating_sub(1);
                super::pace(most, cancel)?;
                if most == 0 {
                    break;
                }
            }
        }
        Ok(())
    }

    /// Whether `d` is within the circle through the corners of `t`, clear of its rim.
    fn thin(&self, t: Tri, d: u32) -> Result<bool> {
        let [dx, dy] = seen(self.points.near(d)?, self.axis);
        let [a, b, c] = self.points.corners(t)?.map(|p| {
            let [x, y] = seen(p, self.axis);
            let (x, y) = (x - dx, y - dy);
            [x, y, x * x + y * y]
        });
        let part = |[_, _, r]: [f64; 3], [px, py, _]: [f64; 3], [qx, qy, _]: [f64; 3]| {
            (
                r * (px * qy - py * qx),
                r * (px * qy).abs() + r * (py * qx).abs(),
            )
        };
        let ((p, pp), (q, qq), (r, rr)) = (part(a, b, c), part(b, c, a), part(c, a, b));
        Ok((p + q + r) * f64::from(self.sign) > 1.0e-9 * (pp + qq + rr))
    }

    /// Make the line from `u` to `v` a run of edges, in one or more pieces where points lie on it.
    fn draw(&mut self, u: u32, v: u32, cancel: &mut dyn FnMut() -> bool) -> Result<()> {
        let mut from = u;
        for _ in 0..=self.triangles.len().saturating_mul(3) {
            if from == v {
                return Ok(());
            }
            super::stop(cancel)?;
            from = self.draw_piece(from, v, cancel)?;
        }
        Err(LOST)
    }

    /// The first piece of a line: the point it ends at.
    fn draw_piece(&mut self, u: u32, v: u32, cancel: &mut dyn FnMut() -> bool) -> Result<u32> {
        if self.left.contains_key(&[u, v]) || self.left.contains_key(&[v, u]) {
            self.fixed.insert(undirected([u, v]));
            return Ok(v);
        }
        // The edge across from `u` that the line leaves its triangle by.
        let mut first = None;
        self.points.spend(self.triangles.len())?;
        for &t in &self.triangles {
            let [p, q] = match t {
                [a, b, c] if a == u => [b, c],
                [a, b, c] if b == u => [c, a],
                [a, b, c] if c == u => [a, b],
                _ => continue,
            };
            let end = match (self.turn(u, v, p)?, self.turn(u, v, q)?) {
                (0, 1) => p,
                (-1, 0) => q,
                (-1, 1) => {
                    first = Some([p, q]);
                    break;
                }
                _ => continue,
            };
            self.fixed.insert(undirected([u, end]));
            return Ok(end);
        }
        let mut edge = first.ok_or(LOST)?;
        let mut crossed = VecDeque::new();
        let end = loop {
            if self.fixed.contains(&undirected(edge)) {
                return Err(Trouble::Crossing);
            }
            crossed.push_back(edge);
            if crossed.len() > self.triangles.len().saturating_mul(2) {
                return Err(LOST);
            }
            let [p, q] = edge;
            let (_, r) = self.beside([q, p]).ok_or(LOST)?;
            match if r == v { 0 } else { self.turn(u, v, r)? } {
                0 => break r,
                1 => edge = [p, r],
                _ => edge = [r, q],
            }
        };
        let most = crossed
            .len()
            .saturating_mul(crossed.len())
            .saturating_mul(4)
            + 64;
        self.points.spend(crossed.len())?;
        for n in 0..most {
            if n % 1024 == 1023 {
                self.points.spend(1024)?;
                super::stop(cancel)?;
            }
            let Some([p, q]) = crossed.pop_front() else {
                self.fixed.insert(undirected([u, end]));
                return Ok(end);
            };
            match self.flip([p, q])? {
                Some([x, y]) if x != u && y != u && x != end && y != end => {
                    if self.turn(u, end, x)? * self.turn(u, end, y)? < 0 {
                        crossed.push_back([x, y]);
                    }
                }
                Some(_) => {}
                None => crossed.push_back([p, q]),
            }
        }
        if crossed.is_empty() {
            self.fixed.insert(undirected([u, end]));
            return Ok(end);
        }
        Err(LOST)
    }
}
