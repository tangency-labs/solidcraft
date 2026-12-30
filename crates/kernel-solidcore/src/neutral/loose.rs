//! Wire edges and free vertices read from a neutral model.
//!
//! solidcore's assembly stage makes records of faces alone. The record itself holds the rest
//! (`docs/native-brep.md`, "Shells"): the wire edges embedded in a face shell, a wire shell, a
//! vertex shell. A region's are added here to the record its faces were assembled into, as the
//! assembly would add an edge: on its curve between its vertices, the way round whose ends lie
//! nearer them, a conic with its NURBS form, each tolerance covering what it holds. The record is
//! then put in canonical order and validated by its own code ([`Brep::canonical`]).
//!
//! A record shell is connected, so wire edges that meet a face of their model shell are embedded
//! in it, and each piece of the others is a wire shell of its own.

use std::collections::{BTreeMap, HashMap, HashSet};

use solidcore_record::brep::{Brep, Curve, Edge, Loop, Region, Shell, VERSION, Vertex};
use solidcore_step::topology::MAX_FIT_TOLERANCE;
use solidcraft_kernel_api::neutral as model;
use solidcraft_kernel_services::brep::eval::CurveEval;
use solidcraft_kernel_services::brep::form;

use super::read::{Carried, Read, Reader, Used, named, refused};
use super::{P3, along, dot, sub, unit};
use crate::Result;

/// A vertex's tolerance over how far it lies off its edge's end: the kernel holds a vertex's gap
/// to half its zone, which is half the tolerance.
const OVER_GAP: f64 = 4.0;
/// The faces of a shell, among the vertices its wire edges join.
const FACES: u32 = u32::MAX;

/// The record of nothing, at `tolerance`.
pub(super) fn nothing(tolerance: f64) -> Read {
    let regions = vec![Region { shells: Vec::new(), void: false }];
    let brep = Brep { version: VERSION, tolerance, regions, shells: Vec::new(), faces: Vec::new(), edges: Vec::new(), vertices: Vec::new() };
    Read { brep, faces: Vec::new(), edges: Vec::new() }
}

/// A region's faces as read, and what is needed to add its wire edges and free vertices.
pub(super) struct Loose<'r, 'm> {
    r: &'r Reader<'m>,
    read: Read,
    /// Model vertex → the one it is the same as, where an edge of no length joins them.
    one_with: HashMap<usize, usize>,
    /// The model vertices and edges on the region's faces.
    vertices_on_faces: HashSet<usize>,
    edges_on_faces: HashSet<usize>,
    /// The record vertex each model vertex of the faces' edges is; `None` where that is not told.
    ends: HashMap<usize, Option<u32>>,
    /// The record vertex at each point of the faces' own; `None` where there are several.
    at: HashMap<[u64; 3], Option<u32>>,
    /// Model vertex → the record's.
    made: HashMap<usize, u32>,
}

fn bits(p: P3) -> [u64; 3] {
    // Both zeros are one place.
    p.map(|x| (x + 0.0).to_bits())
}

fn index(n: usize) -> Result<u32> {
    u32::try_from(n).map_err(|_| refused("more items than a record holds"))
}

fn root(parent: &mut HashMap<u32, u32>, v: u32) -> u32 {
    let mut at = v;
    while let Some(&up) = parent.get(&at) {
        // Halved on the way, so a long chain is walked once.
        if let Some(&over) = parent.get(&up) {
            parent.insert(at, over);
        }
        at = up;
    }
    at
}

fn join(parent: &mut HashMap<u32, u32>, a: u32, b: u32) {
    let (a, b) = (root(parent, a), root(parent, b));
    if a != b {
        parent.insert(a, b);
    }
}

impl<'r, 'm> Loose<'r, 'm> {
    pub(super) fn new(
        r: &'r Reader<'m>,
        read: Read,
        one_with: HashMap<usize, usize>,
        vertices_on_faces: HashSet<usize>,
        edges_on_faces: HashSet<usize>,
    ) -> Result<Self> {
        let mut at = HashMap::with_capacity(read.brep.vertices.len());
        for (i, v) in read.brep.vertices.iter().enumerate() {
            let i = index(i)?;
            at.entry(bits(v.point)).and_modify(|one| *one = None).or_insert(Some(i));
        }
        let mut loose = Loose { r, read, one_with, vertices_on_faces, edges_on_faces, ends: HashMap::new(), at, made: HashMap::new() };
        loose.ends = loose.ends_of_edges()?;
        Ok(loose)
    }

    /// Which record vertex each model vertex became, by the edges they end: two corners of the
    /// model at one place are told apart by the edges that meet in each.
    fn ends_of_edges(&self) -> Result<HashMap<usize, Option<u32>>> {
        let mut ends = HashMap::<usize, Option<u32>>::new();
        for (now, from) in self.read.brep.edges.iter().zip(&self.read.edges) {
            let Some(was) = from.and_then(|e| self.r.m.edges.get(e)) else { continue };
            let [start, end] = [self.model_vertex(&was.start)?, self.model_vertex(&was.end)?];
            for v in [start, end] {
                let Some(place) = self.r.m.vertices.get(v) else { continue };
                let place = bits(self.r.point(place.point)?);
                let mut there = now.vertices.into_iter().filter(|&x| self.read.brep.vertices.get(x as usize).is_some_and(|x| bits(x.point) == place));
                // An edge split on the way has its own vertices between, at neither end's place.
                let Some(one) = there.next() else { continue };
                // Both ends at one place: the edge does not say which is which.
                let told = there.all(|x| x == one).then_some(one);
                ends.entry(v).and_modify(|x| *x = x.filter(|x| Some(*x) == told)).or_insert(told);
            }
        }
        Ok(ends)
    }

    /// The region with the wire edges and free vertices of `shells` in it.
    pub(super) fn add(mut self, shells: &[&'m model::Shell], used: &mut Used<'m>) -> Result<Read> {
        // In the material of a solid's region, else in the space around.
        let region = self.read.brep.regions.iter().skip(1).position(|r| !r.void).map_or(0, |i| i + 1);
        for shell in shells.iter().filter(|s| !s.wire_edges.is_empty()) {
            let mut edges = Vec::with_capacity(shell.wire_edges.len());
            for id in &shell.wire_edges {
                edges.push(self.edge(id, used).map_err(|e| named("wire edge", id, e))?);
            }
            self.hang(&edges, shell, region)?;
        }
        for id in shells.iter().flat_map(|s| &s.free_vertices) {
            if !used.free_vertices.insert(id) {
                return Err(refused(format!("the free vertex {id} is listed twice")));
            }
            let v = self.model_vertex(id)?;
            if self.vertices_on_faces.contains(&v) || self.made.contains_key(&v) {
                return Err(refused(format!("the free vertex {id} bounds an edge or a face")));
            }
            let vertex = self.vertex(id)?;
            self.shell(Shell::Vertex { vertex }, region)?;
        }
        let part = self.read.brep.canonical().map_err(refused)?;
        let of = |from: &[Option<usize>], now: &[u32]| now.iter().map(|&i| from.get(i as usize).copied().flatten()).collect();
        Ok(Read { faces: of(&self.read.faces, &part.faces), edges: of(&self.read.edges, &part.edges), brep: part.brep })
    }

    fn shell(&mut self, shell: Shell, region: usize) -> Result<()> {
        let s = index(self.read.brep.shells.len())?;
        self.read.brep.shells.push(shell);
        self.read.brep.regions.get_mut(region).ok_or_else(|| refused("no region for a shell"))?.shells.push(s);
        Ok(())
    }

    /// Record edges `edges`, the wire edges of `shell`: embedded in its faces' record shell where
    /// they meet it, and a wire shell of `region` for each other connected piece.
    fn hang(&mut self, edges: &[u32], shell: &model::Shell, region: usize) -> Result<()> {
        let mut parent = HashMap::new();
        let host = self.host(shell)?;
        if let Some(host) = host {
            for v in self.on_shell(host)? {
                join(&mut parent, v, FACES);
            }
        }
        let ends = |e: u32| self.read.brep.edges.get(e as usize).map(|x| x.vertices).ok_or_else(|| refused("no such edge"));
        for &e in edges {
            let [a, b] = ends(e)?;
            join(&mut parent, a, b);
        }
        let faces = root(&mut parent, FACES);
        let (mut embedded, mut pieces) = (Vec::new(), BTreeMap::<u32, Vec<u32>>::new());
        for &e in edges {
            match root(&mut parent, ends(e)?[0]) {
                piece if piece == faces => embedded.push(e),
                piece => pieces.entry(piece).or_default().push(e),
            }
        }
        if let Some(Shell::Faces { wires, .. }) = host.and_then(|s| self.read.brep.shells.get_mut(s)) {
            wires.extend(embedded);
        }
        for edges in pieces.into_values() {
            self.shell(Shell::Wire { edges }, region)?;
        }
        Ok(())
    }

    /// The record shell `shell`'s faces are in; `None` for one without faces.
    fn host(&self, shell: &model::Shell) -> Result<Option<usize>> {
        let Some(face) = shell.faces.first() else { return Ok(None) };
        let face = Some(self.r.ids.faces.get(face)?);
        let f = self.read.faces.iter().position(|from| *from == face).ok_or_else(|| refused("a shell whose first face was not made"))?;
        let holds = |s: &Shell| matches!(s, Shell::Faces { faces, .. } if faces.iter().any(|x| x.face as usize == f));
        Ok(self.read.brep.shells.iter().position(holds))
    }

    /// The record vertices on the faces of record shell `s`.
    fn on_shell(&self, s: usize) -> Result<Vec<u32>> {
        let b = &self.read.brep;
        let Some(Shell::Faces { faces, .. }) = b.shells.get(s) else { return Err(refused("no shell of faces")) };
        let mut on = Vec::new();
        for l in faces.iter().filter_map(|f| b.faces.get(f.face as usize)).flat_map(|f| &f.loops) {
            match l {
                Loop::Vertex { vertex } => on.push(*vertex),
                Loop::Edges { edges } => on.extend(edges.iter().filter_map(|u| b.edges.get(u.edge as usize)).flat_map(|e| e.vertices)),
            }
        }
        Ok(on)
    }

    fn model_vertex(&self, id: &str) -> Result<usize> {
        let v = self.r.ids.vertices.get(id)?;
        Ok(self.one_with.get(&v).copied().unwrap_or(v))
    }

    /// Model vertex `id` in the record: the faces' own where it is on one.
    fn vertex(&mut self, id: &str) -> Result<u32> {
        let v = self.model_vertex(id)?;
        if let Some(made) = self.made.get(&v) {
            return Ok(*made);
        }
        let from = self.r.m.vertices.get(v).ok_or_else(|| refused("no such vertex"))?;
        let point = self.r.point(from.point)?;
        let made = if self.vertices_on_faces.contains(&v) {
            // By its edges, and one that no edge tells of, a pole's, by its place.
            let by_place = || self.at.get(&bits(point)).copied().flatten();
            let by_edges = self.ends.get(&v).copied().flatten();
            by_edges
                .or_else(by_place)
                .ok_or_else(|| refused(format!("which vertex of its faces {id} became could not be told, and a wire edge ends there")))?
        } else {
            let tolerance = self.tolerance(from.tolerance, "a vertex's tolerance")?;
            self.read.brep.vertices.push(Vertex { point, tolerance });
            index(self.read.brep.vertices.len() - 1)?
        };
        self.made.insert(v, made);
        Ok(made)
    }

    /// A stated tolerance in millimetres, the record's at least.
    fn tolerance(&self, stated: Option<f64>, what: &str) -> Result<f64> {
        let t = self.r.length(stated.unwrap_or(0.0), what)?;
        if t > MAX_FIT_TOLERANCE {
            return Err(refused(format!("{what} is {t} mm")));
        }
        Ok(t.max(self.read.brep.tolerance))
    }

    fn point(&self, v: u32) -> Result<P3> {
        self.read.brep.vertices.get(v as usize).map(|x| x.point).ok_or_else(|| refused("no such vertex"))
    }

    /// Model edge `id` in the record, no face on it.
    fn edge(&mut self, id: &'m str, used: &mut Used<'m>) -> Result<u32> {
        let r = self.r;
        let (from, edge) = r.ids.edges.of(&r.m.edges, id)?;
        if !used.wire_edges.insert(id) {
            return Err(refused("listed twice"));
        }
        if self.edges_on_faces.contains(&from) {
            return Err(refused("it bounds a face"));
        }
        let mut vertices = [self.vertex(&edge.start)?, self.vertex(&edge.end)?];
        let ends = [self.point(vertices[0])?, self.point(vertices[1])?];
        let (carried, interval) = match &edge.carrier {
            model::EdgeCarrier::Free | model::EdgeCarrier::Endpoints(_) => (None, None),
            model::EdgeCarrier::Curve(c) => (r.curve(c, 0)?, None),
            model::EdgeCarrier::Bounded { curve, interval } => (r.curve(curve, 0)?, Some(*interval)),
        };
        let (curve, interval) = match (carried, interval) {
            (None, _) => return Err(refused("an edge without a curve, and no face to say where it lies")),
            (Some(carried), Some(interval)) => {
                let (curve, interval, _) = r.bounded(carried, interval)?;
                (curve, interval)
            }
            // The line between its vertices, each at the nearest point of it. Its speed doesn't count
            // here, and the square of a very long or short direction is not finite or nothing.
            (Some(Carried::Line { origin, direction }), None) => {
                let d = unit(direction).ok_or_else(|| refused("an edge on a line without a direction"))?;
                let [start, end] = ends.map(|p| along(origin, d, dot(sub(p, origin), d)));
                (Curve::Line { start, end }, [0.0, 1.0])
            }
            (Some(_), None) => return Err(refused("an edge without its parameters, on a curve that is not a line")),
        };
        let eval = CurveEval::new(&curve).map_err(refused)?;
        let at = |t: f64| eval.point(t).map(|p| [p.x, p.y, p.z]).ok_or_else(|| refused(format!("no point of its curve at {t}")));
        let on = [at(interval[0])?, at(interval[1])?];
        let gap = |a: P3, b: P3| {
            let d = sub(a, b);
            dot(d, d).sqrt()
        };
        let [mut with, against] = [[gap(on[0], ends[0]), gap(on[1], ends[1])], [gap(on[0], ends[1]), gap(on[1], ends[0])]];
        if against[0].max(against[1]) < with[0].max(with[1]) {
            vertices.reverse();
            with = against;
        }
        let tolerance = self.tolerance(edge.tolerance, "an edge's tolerance")?;
        for (v, gap) in vertices.into_iter().zip(with) {
            if !(gap <= MAX_FIT_TOLERANCE) {
                return Err(refused(format!("a vertex lies {gap} mm off its end")));
            }
            if let Some(x) = self.read.brep.vertices.get_mut(v as usize) {
                x.tolerance = x.tolerance.max(tolerance).max((OVER_GAP * gap).min(MAX_FIT_TOLERANCE));
            }
        }
        // A circle or ellipse is held on its NURBS form, the interval with it.
        let (curve, interval, nurbs) = match form::edge(&curve, interval, std::iter::empty(), self.read.brep.tolerance) {
            Some((curve, _, Some((form, interval)))) => (curve, interval, Some(form)),
            Some((curve, interval, None)) => (curve, interval, None),
            None => return Err(refused("an arc of more than a turn")),
        };
        self.read.brep.edges.push(Edge { curve, nurbs: nurbs.map(Into::into), interval, vertices, tolerance, uses: Vec::new() });
        self.read.edges.push(Some(from));
        index(self.read.brep.edges.len() - 1)
    }
}
