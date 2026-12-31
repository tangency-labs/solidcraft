//! The storeys and buildings of a FreeCAD file, whose own shapes repeat what they hold.
//!
//! FreeCAD groups a building's walls, slabs and windows in storeys, and the storeys in a building
//! (`App::GeometryPython` objects with their members in `Group`). Each stores a shape of its own,
//! all its members' shapes together, and is marked visible beside them, so every wall would come
//! in once for itself, once for its storey and once for the building (#45427).
//! [`hide_storey_copies`] hides each solid of such a shape that lies on one of a member's. A member
//! the user hid then stays hidden, as its copies are. A solid no member has stays: a storey's shape
//! can be the only place the file keeps one (an array of beams that stores no shape itself).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::{admission::EvaluationAdmission, finite_or_refusal, model_curve_point_by_id, model_surface_point_by_id};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{Edge, Face};

/// The FreeCAD type of a storey, a building and the like.
const STOREY: &str = "App::GeometryPython";
/// What the types of FreeCAD's plain groups, which have no shape, start with.
const PLAIN_GROUP: &str = "App::DocumentObjectGroup";
/// Points closer than this (mm) along each axis are one point: the same shape, placed once by its
/// own object and once inside a storey's shape, differs by rounding alone.
const SAME: f64 = 1e-6;
/// Steps spent comparing one file's shapes, at most. What is not compared by then stays as it is.
const WORK: usize = 1 << 26;

/// Mark hidden, in the shape of each FreeCAD storey or building in `ir`, the solids that repeat its
/// members': the objects its `Group` lists, and what the storeys and plain groups among them hold. A
/// solid none of them has stays as it is, so a storey whose members are not in the file keeps its
/// whole shape. A member counts whether or not it is hidden, a storey among them too, so a building
/// repeats such a storey. Run it once each body is placed
/// ([`crate::decode::fold_freecad_bodies`]).
pub(crate) fn hide_storey_copies(ir: &mut CadIr) {
    let work = WorkBudget::new(WORK);
    let storeys = storeys(ir, &work);
    if storeys.is_empty() {
        return;
    }
    let wanted: BTreeSet<usize> = storeys.iter().flat_map(|s| s.own.iter().chain(&s.members)).copied().collect();
    let shapes = shapes(ir, &wanted, &work);
    let copies: Vec<(usize, Vec<usize>)> = storeys.iter().flat_map(|s| s.repeated(&shapes, &work)).collect();
    for (body, regions) in copies {
        if shapes.get(&body).is_some_and(|shape| shape.len() == regions.len()) {
            if let Some(body) = ir.geometry.bodies.get_mut(body) {
                body.visible = Some(false);
            }
        } else {
            // A body that cannot be parted comes in whole, as it did.
            let _ = part_off_hidden(ir, body, &regions);
        }
    }
    // The model lists its bodies by id.
    ir.geometry.bodies.sort_by(|a, b| a.id.cmp(&b.id));
}

/// Move the regions at the places `regions` out of the body at `body` into a hidden body of their
/// own, listed last. `None`, with nothing changed, where more names the body than its definition and
/// the bodies no feature made: that would have to be parted too.
fn part_off_hidden(ir: &mut CadIr, body: usize, regions: &[usize]) -> Option<()> {
    let whole = ir.geometry.bodies.get(body)?;
    let mut copies = whole.clone();
    copies.id = BodyId::mint(format!("{}:copies", whole.id)).ok()?;
    copies.visible = Some(false);
    let whole = whole.id.clone();
    if ir.model.tessellations.iter().any(|t| t.of.body() == Some(&whole)) || ir.design.scopes.iter().any(|s| !s.unproduced.contains(&whole)) {
        return None;
    }
    ir.model.product_definitions.iter_mut().find(|d| d.bodies.contains(&whole))?.bodies.push(copies.id.clone());
    for scope in &mut ir.design.scopes {
        scope.unproduced.insert(copies.id.clone());
    }
    for &region in regions {
        if let Some(region) = ir.geometry.regions.get_mut(region) {
            region.body = copies.id.clone();
        }
    }
    ir.geometry.bodies.push(copies);
    Some(())
}

/// A storey's bodies and its members', by their places in the model's list of bodies.
struct Storey {
    own: Vec<usize>,
    members: Vec<usize>,
}

/// The storeys and buildings of `ir` that have a shape, and members with shapes. One that holds
/// itself (a damaged file) is left out: it would be a copy of its own shape.
fn storeys(ir: &CadIr, work: &WorkBudget) -> Vec<Storey> {
    let Some(objects) = ir.native.namespace_any("fcstd").and_then(|n| n.arenas().get("objects")) else { return Vec::new() };
    let text = |v: Option<serde_json::Value>| v.and_then(|v| v.as_str().map(str::to_string));
    // The members of each group and storey, and which are storeys. An object goes by the key of its
    // id, its name as ids spell it (`fcstd:native:object#<key>`).
    let mut groups: HashMap<&str, Vec<String>> = HashMap::new();
    let mut named: Vec<&str> = Vec::new();
    for object in objects.iter() {
        let Some(kind) = text(object.field("type_name")) else { continue };
        if kind != STOREY && !kind.starts_with(PLAIN_GROUP) {
            continue;
        }
        let (Some((_, key)), Some(xml)) = (object.id().split_once('#'), text(object.field("raw_xml"))) else { continue };
        if kind == STOREY {
            named.push(key);
        }
        groups.insert(key, group_members(&xml));
    }
    if named.is_empty() {
        return Vec::new();
    }
    let keys: HashMap<String, &str> = objects.iter().filter_map(|o| Some((text(o.field("name"))?, o.id().split_once('#')?.1))).collect();
    let (groups, keys) = (&groups, &keys);
    let held = |group: &str| groups.get(group).into_iter().flatten().filter_map(move |name| keys.get(name.as_str()).copied());
    // A FreeCAD body's id names its object (`fcstd:model:body#<key>:...`).
    let mut bodies: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, body) in ir.geometry.bodies.iter().enumerate() {
        if let Some(object) = body.id.as_str().strip_prefix("fcstd:model:body#").and_then(|rest| rest.split(':').next()) {
            bodies.entry(object).or_default().push(i);
        }
    }
    let mut out = Vec::new();
    for storey in named {
        let Some(own) = bodies.get(storey) else { continue };
        let mut members = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        let mut next: Vec<&str> = held(storey).collect();
        while let Some(member) = next.pop() {
            if !seen.insert(member) {
                continue;
            }
            let shape = bodies.get(member).map(Vec::as_slice).unwrap_or_default();
            if !work.charge_by(1 + shape.len()) {
                break;
            }
            members.extend(shape);
            next.extend(held(member));
        }
        if !members.is_empty() && !seen.contains(storey) {
            out.push(Storey { own: own.clone(), members });
        }
    }
    out
}

/// The object names the `Group` property lists in `xml`, an object's data as the file has it.
fn group_members(xml: &str) -> Vec<String> {
    let Some((_, group)) = xml.split_once("<Property name=\"Group\"") else { return Vec::new() };
    let group = group.split_once("</Property>").map_or(group, |(g, _)| g);
    group.split("<Link value=\"").skip(1).filter_map(|link| Some(link.split_once('"')?.0.to_string())).collect()
}

impl Storey {
    /// Each body of this storey's shape with solids that lie on a member's, and those solids, by
    /// their regions' places in the model's list.
    fn repeated(&self, shapes: &HashMap<usize, Shape>, work: &WorkBudget) -> Vec<(usize, Vec<usize>)> {
        let mut members: Cells<&Solid> = Cells::default();
        for solid in self.members.iter().filter_map(|b| shapes.get(b)).flatten().filter_map(|(_, solid)| solid.as_ref()) {
            if !work.charge() {
                return Vec::new();
            }
            members.add(solid.low, solid);
        }
        let held = |solid: &Solid| members.around(solid.low).take_while(|_| work.charge()).any(|m| solid.lies_on(m, work));
        let copies = |body: &usize| -> Vec<usize> {
            shapes.get(body).into_iter().flatten().filter(|(_, solid)| solid.as_ref().is_some_and(held)).map(|(region, _)| *region).collect()
        };
        self.own.iter().map(|body| (*body, copies(body))).filter(|(_, regions)| !regions.is_empty()).collect()
    }
}

/// A body's solids (or loose surfaces and wires), each with its region's place in the model's list,
/// and `None` where it could not be read well enough to compare.
type Shape = Vec<(usize, Option<Solid>)>;

/// A solid as it is compared with another: how many faces and edges it has, and where its corners
/// are, the middle of each edge and the middle of each spline surface, which its edges do not fix.
struct Solid {
    faces: usize,
    edges: usize,
    points: Vec<[f64; 3]>,
    /// The least and the greatest of its points' coordinates along each axis.
    low: [f64; 3],
    high: [f64; 3],
}

impl Solid {
    /// `None` for a solid with no point to compare.
    fn new(faces: usize, edges: usize, points: Vec<[f64; 3]>) -> Option<Self> {
        let first = *points.first()?;
        let bound = |pick: fn(f64, f64) -> f64| points.iter().fold(first, |b, p| std::array::from_fn(|i| pick(b[i], p[i])));
        let (low, high) = (bound(f64::min), bound(f64::max));
        Some(Self { faces, edges, points, low, high })
    }

    /// Whether this solid and `other` are the same one in the same place.
    fn lies_on(&self, other: &Self, work: &WorkBudget) -> bool {
        // Each point of `b` is one of `a`'s.
        let covers = |a: &Self, b: &Self| {
            let mut cells = Cells::default();
            a.points.iter().for_each(|p| cells.add(*p, *p));
            b.points.iter().all(|p| cells.around(*p).take_while(|_| work.charge()).any(|q| near(p, q)))
        };
        (self.faces, self.edges, self.points.len()) == (other.faces, other.edges, other.points.len())
            && near(&self.low, &other.low)
            && near(&self.high, &other.high)
            && work.charge_by(self.points.len())
            && covers(self, other)
            && covers(other, self)
    }
}

/// Whether `a` and `b` are one point ([`SAME`]).
fn near(a: &[f64; 3], b: &[f64; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= SAME)
}

/// Things kept by where they are, in cubes of side [`SAME`], to find those near a point.
struct Cells<T>(HashMap<[i64; 3], Vec<T>>);

impl<T> Default for Cells<T> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<T> Cells<T> {
    fn cell(at: [f64; 3]) -> [i64; 3] {
        at.map(|v| (v / SAME).floor() as i64)
    }

    fn add(&mut self, at: [f64; 3], thing: T) {
        self.0.entry(Self::cell(at)).or_default().push(thing);
    }

    /// What is in the cube that holds `at` and in the 26 around it: all that is near it, and some
    /// a little farther.
    fn around(&self, at: [f64; 3]) -> impl Iterator<Item = &T> {
        let [x, y, z] = Self::cell(at);
        (0..27i64)
            .filter_map(move |n| {
                let cube = [x.saturating_add(n % 3 - 1), y.saturating_add(n / 3 % 3 - 1), z.saturating_add(n / 9 - 1)];
                self.0.get(&cube)
            })
            .flatten()
    }
}

/// What a region of a body (a solid, or a loose surface or wire) is made of.
#[derive(Default)]
struct Parts<'a> {
    faces: Vec<&'a Face>,
    edges: BTreeSet<&'a str>,
    vertices: BTreeSet<&'a str>,
}

/// The shapes of `ir`'s bodies at the places `wanted`.
fn shapes(ir: &CadIr, wanted: &BTreeSet<usize>, work: &WorkBudget) -> HashMap<usize, Shape> {
    let g = &ir.geometry;
    let bodies: HashMap<&str, usize> = wanted.iter().filter_map(|&i| Some((g.bodies.get(i)?.id.as_str(), i))).collect();
    // Which region each shell, face and loop is in, by the region's place in the model's list.
    let regions: HashMap<&str, usize> =
        g.regions.iter().enumerate().filter(|(_, r)| bodies.contains_key(r.body.as_str())).map(|(i, r)| (r.id.as_str(), i)).collect();
    let shells: HashMap<&str, usize> = g.shells.iter().filter_map(|s| Some((s.id.as_str(), *regions.get(s.region.as_str())?))).collect();
    let faces: HashMap<&str, usize> = g.faces.iter().filter_map(|f| Some((f.id.as_str(), *shells.get(f.shell.as_str())?))).collect();
    let loops: HashMap<&str, usize> = g.loops.iter().filter_map(|l| Some((l.id.as_str(), *faces.get(l.face.as_str())?))).collect();

    let mut parts: BTreeMap<usize, Parts<'_>> = regions.values().map(|&r| (r, Parts::default())).collect();
    for shell in &g.shells {
        if let Some(p) = shells.get(shell.id.as_str()).and_then(|r| parts.get_mut(r)) {
            p.edges.extend(shell.wire_edges().map(|e| e.as_str()));
            p.vertices.extend(shell.free_vertices().map(|v| v.as_str()));
        }
    }
    for face in &g.faces {
        if let Some(p) = faces.get(face.id.as_str()).and_then(|r| parts.get_mut(r)) {
            p.faces.push(face);
        }
    }
    for l in &g.loops {
        if let Some(p) = loops.get(l.id.as_str()).and_then(|r| parts.get_mut(r)) {
            p.vertices.extend(l.vertices().map(|v| v.as_str()));
        }
    }
    for coedge in &g.coedges {
        if let Some(p) = loops.get(coedge.owner_loop.as_str()).and_then(|r| parts.get_mut(r)) {
            p.edges.insert(coedge.edge.as_str());
        }
    }

    let index = ModelIndex::new_model_only(ir);
    let edges: HashMap<&str, &Edge> = g.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    let surfaces: HashMap<&str, &SurfaceGeometry> = g.surfaces.iter().map(|s| (s.id.as_str(), &s.geometry)).collect();
    let mut out: HashMap<usize, Shape> = HashMap::new();
    for (place, parts) in parts {
        let Some(region) = g.regions.get(place) else { continue };
        let Some(&body) = bodies.get(region.body.as_str()) else { continue };
        let placement = g.bodies.get(body).and_then(|b| b.transform);
        let placed = |p: Point3| match placement {
            Some(t) => t.apply_point(p).map(|p| p.get()),
            None => Some(p),
        };
        let (faces, edge_count) = (parts.faces.len(), parts.edges.len());
        // A region the file states only in part is not compared.
        let points = if region.unstated.is_none() { points_of(parts, &index, &edges, &surfaces, work) } else { None };
        let points: Option<Vec<[f64; 3]>> = points.and_then(|points| points.into_iter().map(|p| placed(p).map(|p| [p.x, p.y, p.z])).collect());
        out.entry(body).or_default().push((place, points.and_then(|points| Solid::new(faces, edge_count, points))));
    }
    out
}

/// The points a region made of `parts` is compared by ([`Solid`]), in its body's own coordinates.
/// `None` where one of them cannot be computed.
fn points_of<'a>(
    parts: Parts<'a>,
    index: &ModelIndex<'_>,
    edges: &HashMap<&str, &'a Edge>,
    surfaces: &HashMap<&str, &SurfaceGeometry>,
    work: &WorkBudget,
) -> Option<Vec<Point3>> {
    let Parts { faces, edges: used, mut vertices } = parts;
    let mut points = Vec::new();
    for id in used {
        let &edge = edges.get(id)?;
        vertices.extend(edge.vertices().map(|v| v.as_str()));
        // The pole of a sphere or the tip of a cone is an edge with no curve.
        let Some(curve) = edge.curve() else { continue };
        let [from, to] = edge.param_range()?.get();
        let middle = EvaluationAdmission::Standard.within_work_slice(work, |a| model_curve_point_by_id(a, index, curve, 0.5 * (from + to)));
        points.push(finite_or_refusal(middle).ok()??.get());
    }
    for face in faces {
        let Some([u, v]) = surfaces.get(face.surface.as_str())?.solved().and_then(spline_middle) else { continue };
        let middle = EvaluationAdmission::Standard.within_work_slice(work, |a| model_surface_point_by_id(a, index, &face.surface, u, v));
        points.push(finite_or_refusal(middle).ok()??.get());
    }
    for id in vertices {
        points.push(index.vertex_position(id)?.0);
    }
    Some(points)
}

/// The parameters in the middle of a spline surface, however often it is placed; `None` for
/// another surface, which its face's edges fix.
fn spline_middle(mut surface: &SolvedSurfaceGeometry) -> Option<[f64; 2]> {
    while let SolvedSurfaceGeometry::Transformed(placed) = surface {
        surface = placed.basis();
    }
    let SolvedSurfaceGeometry::Nurbs(spline) = surface else { return None };
    let middle = |knots: &[f64], degree: u32| {
        let from = knots.get(degree as usize)?;
        let to = knots.get(knots.len().checked_sub(degree as usize + 1)?)?;
        Some(0.5 * (from + to))
    };
    Some([middle(spline.u_knots(), spline.u_degree())?, middle(spline.v_knots(), spline.v_degree())?])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "Revolved" and "Extruded", each a compound of a solid with a B-spline side and the same solid
    /// moved 100 along y, its faces placed again (`crates/io`'s `fixtures/make_swept_fcstd.py`).
    const SWEPT_FCSTD: &[u8] = include_bytes!("../../io/src/native_cad/fixtures/swept.FCStd");
    /// The parabola y = x² / 20 for x -10..10, extruded 20 mm along z and thickened 2 mm, its ends
    /// B-spline surfaces (`crates/io`'s `fixtures/make_curved_walls_fcstd.py`).
    const TROUGH_FCSTD: &[u8] = include_bytes!("../../io/src/native_cad/fixtures/trough.FCStd");

    /// The shapes of all the bodies in `file`.
    fn all_shapes(file: &[u8]) -> Vec<Shape> {
        let (_, decoded) = crate::decode::decode("part.FCStd", "fcstd", file, &["fcstd"], crate::DEFAULT_MAX_BYTES).unwrap();
        let ir = decoded.into_parts().0;
        shapes(&ir, &(0..ir.geometry.bodies.len()).collect(), &WorkBudget::new(WORK)).into_values().collect()
    }

    /// A B-spline face is compared by its middle too, which its edges do not fix: the trough's upper
    /// end at (0, -1, 20), halfway through its wall.
    #[test]
    fn a_spline_face_is_compared_by_its_middle() {
        let shapes = all_shapes(TROUGH_FCSTD);
        let [shape] = shapes.as_slice() else { panic!("one body, not {}", shapes.len()) };
        let [(_, Some(solid))] = shape.as_slice() else { panic!("one solid to compare, not {}", shape.len()) };
        let from_middle = |p: &[f64; 3]| p.iter().zip([0.0, -1.0, 20.0]).fold(0.0f64, |d, (a, b)| d.max((a - b).abs()));
        assert!(solid.points.iter().any(|p| from_middle(p) < 1e-3), "{:?}", solid.points);
    }

    /// A solid with curved edges and faces lies on its placed copy once moved onto it, and not when
    /// one of the points it is compared by is elsewhere: an edge or a face that bulges more.
    #[test]
    fn a_curved_solid_is_told_from_one_with_other_curves() {
        let work = WorkBudget::new(WORK);
        let shapes = all_shapes(SWEPT_FCSTD);
        assert_eq!(shapes.len(), 2);
        for shape in &shapes {
            let [(_, Some(a)), (_, Some(b))] = shape.as_slice() else { panic!("two solids to compare, not {}", shape.len()) };
            let (first, second) = if a.low[1] < b.low[1] { (a, b) } else { (b, a) };
            let moved = |bulge: f64, at: usize| {
                let mut points: Vec<[f64; 3]> = first.points.iter().map(|[x, y, z]| [*x, y + 100.0, *z]).collect();
                points[at][2] += bulge;
                Solid::new(first.faces, first.edges, points).unwrap()
            };
            assert!(moved(0.0, 0).lies_on(second, &work));
            assert!(!first.lies_on(second, &work), "where it was, 100 mm away");
            for at in 0..first.points.len() {
                assert!(!moved(0.001, at).lies_on(second, &work), "point {at}");
            }
        }
    }

    /// The members are the links of the `Group` property alone, and none where there is no such list.
    #[test]
    fn a_groups_members_are_read_from_its_group_property() {
        let xml = r#"<Object name="Floor"><Properties Count="2"><Property name="Material" type="App::PropertyLink"><Link value="Brick"/></Property>
            <Property name="Group" type="App::PropertyLinkList"><LinkList count="2"><Link value="Wall"/><Link value="Wall001"/></LinkList></Property>
            <Property name="Base" type="App::PropertyLink"><Link value="Line"/></Property></Properties></Object>"#;
        assert_eq!(group_members(xml), ["Wall", "Wall001"]);
        assert!(group_members(&xml.replace("\"Group\"", "\"Other\"")).is_empty());
        assert!(group_members("<Property name=\"Group\"").is_empty());
    }
}
