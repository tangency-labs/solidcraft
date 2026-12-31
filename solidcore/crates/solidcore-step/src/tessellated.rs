//! AP242 tessellated geometry read as plain triangles, from the public EXPRESS entity definitions
//! (ISO 10303-42): <https://steptools.com/docs/stp_aim/html/t_triangulated_surface_set.html>,
//! `t_tessellated_solid.html`, `t_tessellated_shell.html`, `t_triangulated_face.html` and
//! `t_complex_triangulated_face.html` beside it.
//!
//! A `TRIANGULATED_SURFACE_SET` is one set of triangles. A `TESSELLATED_SOLID` or
//! `TESSELLATED_SHELL` lists faces, each a `TRIANGULATED_FACE` (triangles) or a
//! `COMPLEX_TRIANGULATED_FACE` (strips and fans), which usually share one `COORDINATES_LIST`.
//! Every index in the file counts from 1. A corner is an index into the face's `pnindex`, which
//! holds indices into the coordinates, or into the coordinates themselves where `pnindex` is empty.

use std::collections::{HashMap, HashSet};

use solidcore_record::Vec3;

use crate::p21::{Entity, Exchange, Param};
use crate::read::R;
use crate::topology;

// Bound allocations and mesh repair work independently of the exchange parser's text limit.
const MAX_VERTICES: usize = 1_000_000;
const MAX_TRIANGLES: usize = 2_000_000;
/// The triangles a file's solids and shells may take from faces that another one before them lists
/// too: each keeps a mesh of its own, so these come on top of what the file holds.
const MAX_SHARED_TRIANGLES: usize = 20_000_000;

/// The triangles of one tessellated item.
#[derive(Clone, Debug, Default)]
pub struct Tessellation {
    /// The points its triangles use, in millimetres, each point of the file once.
    pub positions: Vec<Vec3>,
    /// Indices into `positions`, in the file's winding (counter-clockwise seen from outside). A
    /// strip may hold triangles of no area, as writers join two runs with.
    pub triangles: Vec<[u32; 3]>,
    /// The faces left out of a solid or a shell, each with its entity id and the reason.
    pub left_out: Vec<String>,
}

/// The tessellated solids and shells that only show an exact body ([`shown_exactly`]).
#[derive(Clone, Debug, Default)]
pub struct ShownExactly {
    /// Each such item, with the bodies it shows.
    pub items: HashMap<u64, Vec<u64>>,
    /// Each body with its solid and shells, any of which may be the item it is read as.
    pub bodies: HashMap<u64, Vec<u64>>,
}

/// Whether an entity name is a tessellated item (not its representation).
pub fn is_name(name: &str) -> bool {
    (name.contains("TESSELLATED") || name.contains("TRIANGULATED")) && !name.ends_with("REPRESENTATION")
}

/// Whether an item is tessellated, any of its partial records counting.
pub fn is_item(e: &Entity) -> bool {
    e.records.iter().any(|r| is_name(&r.name))
}

/// Whether a tessellated item is a piece of a solid or a shell (a face, an edge or a vertex), not
/// a body of its own.
pub fn is_piece(e: &Entity) -> bool {
    e.records.iter().any(|r| is_name(&r.name) && ["_FACE", "_EDGE", "_VERTEX"].iter().any(|kind| r.name.ends_with(kind)))
}

/// Whether an item is a tessellated solid or shell, a list of faces.
pub fn is_faced(e: &Entity) -> bool {
    matches!(e.name(), "TESSELLATED_SOLID" | "TESSELLATED_SHELL")
}

/// Those of `tessellated` (solids and shells) that only show an exact body the file gives too:
/// they, or every one of their faces, are linked to B-rep of the `listed` representation items.
/// Each with those bodies: where none of them gives a body, the triangles are all there is of the
/// part.
pub fn shown_exactly(ex: &Exchange, tessellated: &[u64], listed: impl Iterator<Item = u64>) -> ShownExactly {
    if tessellated.is_empty() {
        return ShownExactly::default();
    }
    // The listed body each solid, shell and face is of, and each body's solid and shells.
    let mut body_of: HashMap<u64, u64> = HashMap::new();
    let mut bodies: HashMap<u64, Vec<u64>> = HashMap::new();
    for body in listed.filter(|id| ex.get(*id).is_some_and(|e| topology::is_solid_item(e.name()))) {
        let mut queue = vec![body];
        while let Some(id) = queue.pop() {
            let Some(e) = ex.get(id) else { continue };
            if body_of.contains_key(&id) {
                continue;
            }
            body_of.insert(id, body);
            if !(topology::is_solid_item(e.name()) || e.name().ends_with("_SHELL")) {
                continue;
            }
            bodies.entry(body).or_default().push(id);
            for p in e.params() {
                queue.extend(p.as_ref_id());
                queue.extend(p.as_list().unwrap_or_default().iter().filter_map(Param::as_ref_id));
            }
        }
    }
    let linked = |e: &Entity, at: usize| e.params().get(at).and_then(Param::as_ref_id).and_then(|id| body_of.get(&id).copied());
    let shows = |e: &Entity| -> Option<Vec<u64>> {
        if let Some(body) = linked(e, 2) {
            return Some(vec![body]);
        }
        // A face without a link is shown by nothing else, so the whole item comes in for it.
        let pieces = e.params().get(1).and_then(Param::as_list).unwrap_or_default().iter().map(|p| p.as_ref_id().and_then(|id| ex.get(id)));
        let faces = pieces.filter(|f| f.is_none_or(|f| !(f.name().ends_with("_EDGE") || f.name().ends_with("_VERTEX"))));
        let of: Option<HashSet<u64>> = faces.map(|f| linked(f?, 4)).collect();
        of.filter(|of| !of.is_empty()).map(|of| of.into_iter().collect())
    };
    let items = tessellated.iter().filter_map(|id| Some((*id, shows(ex.get(*id)?)?))).collect();
    ShownExactly { items, bodies }
}

/// Those of `tessellated` (solids and shells, in this order) left out because the faces they share
/// with one before them come to more than [`MAX_SHARED_TRIANGLES`] in the file.
pub fn shared_too_often(ex: &Exchange, tessellated: &[u64]) -> Vec<u64> {
    shared_beyond(ex, tessellated, MAX_SHARED_TRIANGLES)
}

fn shared_beyond(ex: &Exchange, tessellated: &[u64], limit: usize) -> Vec<u64> {
    let mut triangles: HashMap<u64, usize> = HashMap::new();
    let (mut total, mut out) = (0usize, Vec::new());
    for &id in tessellated {
        let faces = ex.get(id).and_then(|e| e.params().get(1)).and_then(Param::as_list).unwrap_or_default();
        let faces: HashSet<u64> = faces.iter().filter_map(Param::as_ref_id).collect();
        let again = faces.iter().filter_map(|face| triangles.get(face)).fold(0, |n: usize, face| n.saturating_add(*face));
        if again > 0 && total.saturating_add(again) > limit {
            out.push(id);
            continue;
        }
        total = total.saturating_add(again);
        for face in faces {
            triangles.entry(face).or_insert_with(|| ex.get(face).map_or(0, triangles_of));
        }
    }
    out
}

/// How many triangles tessellated face `e` lists.
fn triangles_of(e: &Entity) -> usize {
    let listed = |at: usize| e.params().get(at).and_then(Param::as_list).unwrap_or_default();
    match e.name() {
        "TRIANGULATED_FACE" => listed(6).len(),
        "COMPLEX_TRIANGULATED_FACE" => run_triangles(listed(6), listed(7)),
        _ => 0,
    }
}

/// How many triangles strips and fans hold: one for each point after the first two.
fn run_triangles(strips: &[Param], fans: &[Param]) -> usize {
    strips.iter().chain(fans).map(|run| run.as_list().map_or(0, |r| r.len().saturating_sub(2))).fold(0, usize::saturating_add)
}

/// The triangles of tessellated item `id`, its coordinates in file units scaled by `len`
/// (millimetres per unit). A face of a solid or a shell that cannot be read is left out and named
/// in [`Tessellation::left_out`]; an item with nothing left to show is an error.
pub fn read(ex: &Exchange, id: u64, len: f64) -> R<Tessellation> {
    let e = ex.get(id).ok_or("missing tessellated item")?;
    let mut reader = Reader { ex, len, out: Tessellation::default(), points: Vec::new(), index: HashMap::new(), full: false };
    match e.name() {
        _ if e.is_complex() => return Err(unsupported(e)),
        "TRIANGULATED_SURFACE_SET" => reader.facets(e, 4, false)?,
        _ if is_faced(e) => reader.faces(e)?,
        _ => return Err(unsupported(e)),
    }
    Ok(reader.out)
}

fn unsupported(e: &Entity) -> String {
    format!("tessellated geometry {} is not supported yet", e.name())
}

fn count(p: Option<&Param>, limit: usize) -> R<usize> {
    let n = p.and_then(Param::as_i64).and_then(|n| usize::try_from(n).ok()).ok_or("invalid tessellated count")?;
    if n == 0 || n > limit {
        return Err(format!("tessellated count {n} outside 1..={limit}"));
    }
    Ok(n)
}

fn list(p: Option<&Param>) -> R<&[Param]> {
    p.and_then(Param::as_list).ok_or_else(|| "missing tessellated list".into())
}

/// The place in a list of `len` that the 1-based index `p` names.
fn index(p: &Param, len: usize) -> R<usize> {
    let i = p.as_i64().and_then(|i| usize::try_from(i).ok()).and_then(|i| i.checked_sub(1));
    i.filter(|i| *i < len).ok_or_else(|| "tessellated index refers to a missing vertex".into())
}

/// What the corners of one face (or surface set) index.
struct Corners<'a> {
    /// The `COORDINATES_LIST` (entity id) and its points.
    list: u64,
    points: &'a [Param],
    /// The face's own points: indices into `points`, or empty when it uses them all as they are.
    pnindex: &'a [Param],
    pnmax: usize,
}

struct Reader<'a> {
    ex: &'a Exchange,
    len: f64,
    out: Tessellation,
    /// The file's point (its list and place in it) behind each of `out.positions`.
    points: Vec<(u64, usize)>,
    /// The place in `out.positions` of each file point used so far.
    index: HashMap<(u64, usize), u32>,
    /// The item is over a limit: leaving one face out would not help.
    full: bool,
}

impl<'a> Reader<'a> {
    /// The faces of tessellated solid or shell `e`. Its edges and vertices only draw lines and
    /// points on the same faces.
    fn faces(&mut self, e: &'a Entity) -> R<()> {
        let mut seen = HashSet::new();
        for item in list(e.params().get(1))? {
            let Some(id) = item.as_ref_id() else {
                self.out.left_out.push("an item that is no entity of the file".into());
                continue;
            };
            if !seen.insert(id) {
                continue;
            }
            let (points, triangles) = (self.points.len(), self.out.triangles.len());
            let read = match self.ex.get(id) {
                None => Err("it is not in the file".to_string()),
                Some(f) if f.name().ends_with("_EDGE") || f.name().ends_with("_VERTEX") => continue,
                Some(f) if f.is_complex() => Err(unsupported(f)),
                Some(f) if f.name() == "TRIANGULATED_FACE" => self.facets(f, 5, false),
                Some(f) if f.name() == "COMPLEX_TRIANGULATED_FACE" => self.facets(f, 5, true),
                Some(f) => Err(unsupported(f)),
            };
            let Err(why) = read else { continue };
            if self.full {
                return Err(why);
            }
            // Nothing of a face left out stays behind.
            self.out.triangles.truncate(triangles);
            self.out.positions.truncate(points);
            while self.points.len() > points
                && let Some(point) = self.points.pop()
            {
                self.index.remove(&point);
            }
            self.out.left_out.push(format!("face #{id}: {why}"));
        }
        if !self.out.triangles.is_empty() {
            return Ok(());
        }
        Err(match (self.out.left_out.first(), self.out.left_out.len()) {
            (None, _) => "it has no faces".to_string(),
            (Some(why), 1) => why.clone(),
            (Some(why), n) => format!("none of its {n} faces can be read, the first: {why}"),
        })
    }

    /// The triangles of `e`, whose `pnindex` is its parameter `at` and whose triangles (`runs`:
    /// strips, then fans) come after it.
    fn facets(&mut self, e: &'a Entity, at: usize, runs: bool) -> R<()> {
        let ex = self.ex;
        let p = e.params();
        let id = p.get(1).and_then(Param::as_ref_id).ok_or("missing tessellated coordinates")?;
        let coords = ex.get(id).ok_or("missing tessellated coordinates")?;
        if coords.is_complex() || coords.name() != "COORDINATES_LIST" {
            return Err("unsupported tessellated coordinates".into());
        }
        let npoints = count(coords.params().get(1), MAX_VERTICES)?;
        let points = list(coords.params().get(2))?;
        if points.len() != npoints {
            return Err("tessellated coordinate count does not match npoints".into());
        }
        let pnmax = count(p.get(2), MAX_VERTICES)?;
        let normals = list(p.get(3))?;
        if !normals.is_empty() && normals.len() != 1 && normals.len() != pnmax {
            return Err("invalid tessellated normal count".into());
        }
        let pnindex = list(p.get(at))?;
        if (pnindex.is_empty() && pnmax != npoints) || (!pnindex.is_empty() && pnindex.len() != pnmax) {
            return Err("invalid tessellated coordinate mapping count".into());
        }
        let corners = Corners { list: id, points, pnindex, pnmax };
        let first = list(p.get(at.saturating_add(1)))?;
        if !runs {
            self.room_for(first.len())?;
            for facet in first {
                let [a, b, c] = list(Some(facet))? else { return Err("tessellated triangle must have three indices".into()) };
                let triangle = [self.vertex(&corners, a)?, self.vertex(&corners, b)?, self.vertex(&corners, c)?];
                self.out.triangles.push(triangle);
            }
            return Ok(());
        }
        let fans = list(p.get(at.saturating_add(2)))?;
        self.room_for(run_triangles(first, fans))?;
        for strip in first {
            self.run(&corners, strip, false)?;
        }
        for fan in fans {
            self.run(&corners, fan, true)?;
        }
        Ok(())
    }

    /// The triangles of one strip or fan of points 1, 2, 3, 4, 5...: a strip's are 1 2 3, 3 2 4,
    /// 3 4 5 and so on, every second one turned round so that all face the same way; a fan's are
    /// 1 2 3, 1 3 4, 1 4 5 and so on.
    fn run(&mut self, corners: &Corners, run: &Param, fan: bool) -> R<()> {
        let [a, b, rest @ ..] = list(Some(run))? else { return Err("tessellated strip or fan must have at least three indices".into()) };
        if rest.is_empty() {
            return Err("tessellated strip or fan must have at least three indices".into());
        }
        let (mut a, mut b) = (self.vertex(corners, a)?, self.vertex(corners, b)?);
        let mut turned = false;
        for c in rest {
            let c = self.vertex(corners, c)?;
            self.out.triangles.push(if turned { [b, a, c] } else { [a, b, c] });
            if !fan {
                a = b;
                turned = !turned;
            }
            b = c;
        }
        Ok(())
    }

    /// Checks that `n` more triangles (at least one) keep the item within [`MAX_TRIANGLES`].
    fn room_for(&mut self, n: usize) -> R<()> {
        self.full = self.out.triangles.len().saturating_add(n) > MAX_TRIANGLES;
        if n == 0 || self.full {
            return Err(format!("tessellated triangle count outside 1..={MAX_TRIANGLES}"));
        }
        Ok(())
    }

    /// The place in `out.positions` of the point corner `p` names.
    fn vertex(&mut self, corners: &Corners, p: &Param) -> R<u32> {
        let mut at = index(p, corners.pnmax)?;
        if !corners.pnindex.is_empty() {
            at = index(corners.pnindex.get(at).ok_or("missing tessellated coordinate mapping")?, corners.points.len())?;
        }
        if let Some(i) = self.index.get(&(corners.list, at)) {
            return Ok(*i);
        }
        let [x, y, z] = list(corners.points.get(at))? else { return Err("tessellated coordinate must have three numbers".into()) };
        let number = |p: &Param| p.as_f64().map(|n| n * self.len).ok_or_else(|| "invalid tessellated coordinate".to_string());
        let v = Vec3::new(number(x)?, number(y)?, number(z)?);
        if !v.is_finite() || v.x.abs().max(v.y.abs()).max(v.z.abs()) >= 1e9 {
            return Err("non-finite or huge tessellated coordinate".into());
        }
        if self.out.positions.len() >= MAX_VERTICES {
            self.full = true;
            return Err(format!("more than {MAX_VERTICES} tessellated vertices"));
        }
        let i = u32::try_from(self.out.positions.len()).map_err(|_| "too many tessellated vertices")?;
        self.out.positions.push(v);
        self.points.push((corners.list, at));
        self.index.insert((corners.list, at), i);
        Ok(i)
    }
}

#[cfg(test)]
#[path = "tessellated_tests.rs"]
mod tests;
