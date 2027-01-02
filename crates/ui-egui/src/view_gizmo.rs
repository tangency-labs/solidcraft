//! The custom view navigator: a body of the user's choice drawn in place of the signed axes
//! (`viewport::body_gizmo` draws it). A right-click on any view navigator offers Axes and
//! Custom ([`menu_items`]); Custom opens the Custom View Navigator panel, a feature panel with OK
//! and Cancel ([`start`], [`rows`], [`run_dialog`]): the body is picked in the view, then its
//! texture (the colours, or the body's own) and whether the rotation arrows and
//! Home button go around it. The navigator previews the panel's choices while it is open. OK
//! runs `view.navigator` ([`command`]), which scripts and the control channel run too.
//!
//! The body is kept as a snapshot of its display mesh, stored with the preferences and in
//! settings profiles, so it stays across runs and designs and travels with an exported profile.
//! The snapshot is scaled so its longest side is 2 and packed as 16-bit whole numbers of
//! 1/10000 ([`snapshot`]): every body is the same size in the gizmo, and the stored form stays
//! small. Faces and edges keep their identities, so the gizmo can light one face and outline it.
//! A body with more triangles than the snapshot may hold is thinned first, when it can be
//! (`thinned`): outlines lose their collinear points and flat faces are triangulated again, to
//! within a thousandth of the body's longest side at most, with each face kept (and so its colour).
//! If the chains cannot be thinned enough on a solid, the navigator can use a mesh made to the
//! display's chord tolerance alone, provided it still has every face.
use solidcraft_engine::geom::MeshGeom;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::doc::ModelBody;
use solidcraft_engine::geom::{Mesh, Vec3Geom};

use crate::SolveApp;
use crate::context_menu::act;
use crate::dialogs::Kind;
use crate::prefs::{NavigatorPosition, NavigatorSize, NavigatorStyle, NavigatorTexture};
use crate::selection::{BODIES, SelInput};
use crate::ui_kit::Item;
use solidcraft_engine::Sel;

/// Bodies with more triangles cannot be the gizmo as they are: the snapshot of one at the limit
/// stays well inside a settings profile (about 300 KiB of its 1 MiB), and the gizmo redraws every
/// triangle while the view turns. A body over it is thinned to fit when it can be
/// ([`THINNING`]); only one that cannot be is refused.
pub const MAX_TRIANGLES: usize = 10_000;
/// How far a body over [`MAX_TRIANGLES`] may be thinned, tried in this order until it fits, as
/// parts of its longest side: first only what changes nothing (collinear points, flat faces
/// triangulated again), then outlines moved by up to a quarter, a half and one thousandth of the
/// side. The navigator is a few hundred pixels across, so the last is far under a pixel.
const THINNING: [f64; 4] = [0.0, 2.5e-4, 5e-4, 1e-3];
/// Caps on what a stored snapshot may hold (the preferences file is input like any other).
const MAX_EDGES: usize = 10_000;
const MAX_EDGE_POINTS: usize = 50_000;
/// The most a body's widest way across may be to its thinnest: a long stick or a thin sheet is
/// a line from some sides, too thin to see or click.
const MAX_ASPECT: f64 = 5.0;
/// Slack on [`MAX_ASPECT`] for the packing's rounding (at most about 2e-4 of a width), so a body
/// at the limit is still at it once stored and read back.
const ASPECT_SLACK: f64 = 1e-3;
/// A face number that names no face, in a packed snapshot.
const NO_FACE: u16 = u16::MAX;
const MAX_NAME: usize = 256;
/// Stored units per half longest side.
const UNIT: f64 = 10_000.0;

/// The custom navigator's body.
#[derive(Default)]
pub struct State {
    /// The body drawn in place of the signed axes (`None`: the axes are drawn).
    pub shape: Option<Shape>,
    /// The stored form of `shape`, made once when it is chosen.
    stored: Option<Value>,
}

impl State {
    /// What the preferences file keeps (`null`: no body).
    pub fn stored(&self) -> Value {
        self.stored.clone().unwrap_or(Value::Null)
    }

    /// Read what the preferences file kept; anything unreadable leaves no body.
    pub fn load(&mut self, v: Option<&Value>) {
        self.shape = v.and_then(Shape::from_json);
        self.stored = self.shape.as_ref().map(Shape::to_json);
    }

    fn set(&mut self, shape: Option<Shape>) {
        self.stored = shape.as_ref().map(Shape::to_json);
        self.shape = shape;
    }
}

/// A body's shape as the gizmo draws it.
#[derive(Clone, Debug)]
pub struct Shape {
    /// The body it was taken from (for the window and automation).
    pub name: String,
    /// Different for every snapshot read or taken (what the gizmo's drawing is cached by).
    pub id: u64,
    /// Centred, longest side 2; one vertex per triangle corner, normals smooth within a face.
    pub mesh: Arc<Mesh>,
    /// The body's colour (appearance, material or imported); `None`: the theme's body colour.
    pub colour: Option<[u8; 3]>,
    /// Faces with colours of their own (B-rep face index → colour).
    pub face_colours: BTreeMap<u32, [u8; 3]>,
}

impl Shape {
    /// The snapshot of `mesh` with its colours (`None` when it is empty, flat to a point, or
    /// too large and not to be thinned to fit).
    pub fn of(name: &str, mesh: &Mesh, colour: Option<[u8; 3]>, face_colours: &BTreeMap<u32, [u8; 3]>) -> Option<Shape> {
        Shape::of_with(name, mesh, colour, face_colours, None).ok()
    }

    /// [`Shape::of`] with the source body when available, and
    /// the message id of why a body can't be the gizmo.
    fn of_with(
        name: &str,
        mesh: &Mesh,
        colour: Option<[u8; 3]>,
        face_colours: &BTreeMap<u32, [u8; 3]>,
        body: Option<&ModelBody>,
    ) -> Result<Shape, &'static str> {
        const TOO_DETAILED: &str = "view_gizmo.too_detailed";
        let mesh = fitted(mesh, body)?;
        let stored = snapshot(name, &mesh, colour, face_colours).ok_or(TOO_DETAILED)?;
        Shape::from_json(&stored).ok_or(TOO_DETAILED)
    }

    /// The snapshot of a body of the session's design, in the colours the viewport draws it.
    pub fn of_body(session: &solidcraft_engine::Session, name: &str) -> Option<Shape> {
        Shape::of_named_body(session, name).ok()
    }

    /// [`Shape::of_body`], or why the body can't be the gizmo (a message id).
    fn of_named_body(session: &solidcraft_engine::Session, name: &str) -> Result<Shape, &'static str> {
        let st = session.world_state().map_err(|_| "view_gizmo.no_such_body")?;
        let b = st.body(name).ok_or("view_gizmo.no_such_body")?;
        let to8 = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
        let colour = session.doc.body_color(b).map(|c| c.map(to8));
        let faces =
            session.doc.face_colors(b).into_iter().filter_map(|(f, look)| Some((u32::try_from(f).ok()?, look.color))).take(MAX_TRIANGLES).collect();
        Shape::of_with(name, &b.mesh(), colour, &faces, Some(b))
    }

    /// The stored form, as [`Shape::from_json`] reads it.
    pub fn to_json(&self) -> Value {
        snapshot(&self.name, &self.mesh, self.colour, &self.face_colours).unwrap_or(Value::Null)
    }

    /// The colour of face `face` (`None`: the theme's body colour).
    pub fn colour_of(&self, face: Option<u32>) -> Option<[u8; 3]> {
        face.and_then(|f| self.face_colours.get(&f).copied()).or(self.colour)
    }

    /// Read a stored snapshot ([`snapshot`] packs it); `None` for anything malformed or over the
    /// caps.
    pub fn from_json(v: &Value) -> Option<Shape> {
        let name: String = v.get("name")?.as_str()?.chars().take(MAX_NAME).collect();
        let points: Vec<i16> = numbers(v, "v", 9 * MAX_TRIANGLES)?;
        let words = |key: &str, cap: usize| -> Option<Vec<u16>> { numbers(v, key, cap) };
        let tris = words("t", 3 * MAX_TRIANGLES)?;
        let faces = words("f", MAX_TRIANGLES)?;
        let point = |p: &[i16; 3]| Vec3::new(f64::from(p[0]) / UNIT, f64::from(p[1]) / UNIT, f64::from(p[2]) / UNIT);
        let points = points.as_chunks::<3>().0;
        let mut corners: Vec<([Vec3; 3], u32)> = Vec::new();
        for (t, face) in tris.as_chunks::<3>().0.iter().zip(faces.iter().chain(std::iter::repeat(&0))) {
            let at = |i: u16| points.get(usize::from(i)).map(point);
            // A corner past the points is a damaged snapshot: refuse it rather than draw part of it.
            let (Some(a), Some(b), Some(c)) = (at(t[0]), at(t[1]), at(t[2])) else { return None };
            corners.push(([a, b, c], u32::from(*face)));
        }
        if corners.is_empty() {
            return None;
        }
        // Normals smooth across a face's shared corners, sharp between faces.
        let mut sums: HashMap<(u32, [u64; 3]), Vec3> = HashMap::new();
        let key = |p: Vec3| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
        for (p, face) in &corners {
            let n = (p[1] - p[0]).cross(p[2] - p[0]);
            for v in p {
                let e = sums.entry((*face, key(*v))).or_insert(Vec3::ZERO);
                *e += n;
            }
        }
        let mut mesh = Mesh::default();
        for (p, face) in &corners {
            let flat = (p[1] - p[0]).cross(p[2] - p[0]).normalized().unwrap_or(Vec3::Z);
            let base = u32::try_from(mesh.positions.len()).unwrap_or(u32::MAX);
            for v in p {
                mesh.positions.push(*v);
                mesh.normals.push(sums.get(&(*face, key(*v))).and_then(|n| n.normalized()).unwrap_or(flat));
            }
            mesh.triangles.push([base, base.saturating_add(1), base.saturating_add(2)]);
            mesh.tri_face.push(*face);
        }
        // Edges are optional: a snapshot without readable ones is drawn without its lines.
        let edge_points: Vec<i16> = numbers(v, "e", MAX_EDGE_POINTS * 3).unwrap_or_default();
        let mut edge_points = edge_points.as_chunks::<3>().0.iter().map(point);
        let edge_faces = words("ef", 2 * MAX_EDGES).unwrap_or_default();
        let lengths = v.get("en").and_then(Value::as_array).map(|a| a.iter().take(MAX_EDGES).collect::<Vec<_>>()).unwrap_or_default();
        for (i, n) in lengths.into_iter().enumerate() {
            let Some(n) = n.as_u64().and_then(|n| usize::try_from(n).ok()) else { break };
            let line: Vec<Vec3> = edge_points.by_ref().take(n).collect();
            if line.len() < n {
                break;
            }
            let faces = [2 * i, 2 * i + 1].into_iter().filter_map(|j| edge_faces.get(j).filter(|f| **f != NO_FACE).map(|f| u32::from(*f))).collect();
            mesh.edges.push(line);
            mesh.edge_faces.push(faces);
        }
        let colour = v.get("c").and_then(rgb);
        let face_colours = v
            .get("fc")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .take(MAX_TRIANGLES)
                    .filter_map(|e| {
                        let e = e.as_array()?;
                        let face = u32::try_from(e.first()?.as_u64()?).ok()?;
                        Some((face, rgb(&Value::from(e.get(1..)?.to_vec()))?))
                    })
                    .collect()
            })
            .unwrap_or_default();
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let shape = Shape { name, id, mesh: Arc::new(mesh), colour, face_colours };
        // A stored body meets the limits a picked one does (a hand-edited file or an imported
        // profile could hold a stick), and is kept only if it saves again: a face number or
        // bounds the packer refuses would be drawn now and dropped at the next save.
        (refusal(&shape.mesh).is_none() && shape.to_json().is_object()).then_some(shape)
    }

    /// The direction to look from to see the face of triangle `tri` straight on: a planar
    /// face's normal, or a curved face's at that triangle.
    pub fn face_normal(&self, tri: usize) -> Option<Vec3> {
        let m = &self.mesh;
        let normal = |t: &[u32; 3]| m.tri(t).and_then(|p| (p[1] - p[0]).cross(p[2] - p[0]).normalized());
        let seen = normal(m.triangles.get(tri)?)?;
        let face = *m.tri_face.get(tri)?;
        let mut sum = Vec3::ZERO;
        let mut planar = true;
        for (t, f) in m.triangles.iter().zip(&m.tri_face) {
            if *f != face {
                continue;
            }
            let Some(p) = m.tri(t) else { continue };
            let area = (p[1] - p[0]).cross(p[2] - p[0]);
            planar &= area.normalized().is_none_or(|n| n.dot(seen) > 1.0 - 1e-6);
            sum += area;
        }
        Some(if planar { sum.normalized().unwrap_or(seen) } else { seen })
    }
}

/// A mesh the gizmo can draw as it is: some triangles, not too many, and not too long and thin.
#[cfg(test)]
fn fits(mesh: &Mesh) -> bool {
    refusal(mesh).is_none()
}

/// Why a body can't be the gizmo, as a message id (`None`: it can).
fn refusal(mesh: &Mesh) -> Option<&'static str> {
    if !(1..=MAX_TRIANGLES).contains(&mesh.triangles.len()) {
        return Some("view_gizmo.too_detailed");
    }
    is_thin(&mesh.positions).then_some("view_gizmo.too_thin")
}

/// Whether the points are too long and thin, or flat, to be the gizmo.
fn is_thin(points: &[Vec3]) -> bool {
    let (thinnest, widest) = widths(points);
    !(widest > 0.0 && thinnest * MAX_ASPECT * (1.0 + ASPECT_SLACK) >= widest)
}

/// The mesh the gizmo is made from: `mesh` itself when it is within the limits, else (when it is
/// only too detailed) the same body thinned to fit, else why it can't be (a message id). The
/// thinning is for drawing the navigator only: no model decision reads it.
fn fitted<'a>(mesh: &'a Mesh, body: Option<&ModelBody>) -> Result<Cow<'a, Mesh>, &'static str> {
    let Some(reason) = refusal(mesh) else { return Ok(Cow::Borrowed(mesh)) };
    // Only a body with too many triangles is thinned; a thin one stays refused, as it was.
    if mesh.triangle_count() <= MAX_TRIANGLES || is_thin(&mesh.positions) {
        return Err(reason);
    }
    let solid = body.filter(|b| !b.body.is_mesh());
    let planar = |face: u32| solid.map(|b| b.body.planar_face(face as usize).is_some());
    thinned(mesh, &planar).or_else(|| navigator_mesh(solid?, mesh)).map(Cow::Owned).ok_or(reason)
}

/// Tiny curves in lettering are divided to meet the display's facet angle even when
/// they already meet its chord tolerance. Their walls need not be two-row strips
/// that chain thinning can rebuild (#45537). Ask the exact body for the same chord
/// tolerance alone, only for this small navigator. Every face must still be there
/// to pick, with its own colour.
fn navigator_mesh(body: &ModelBody, original: &Mesh) -> Option<Mesh> {
    if body.body.face_count() > MAX_TRIANGLES {
        return None;
    }
    let tolerance = solidcraft_kernel::MeshTolerance::chord(body.display_tol());
    let mesh = body.body.mesh(&tolerance).ok()?;
    if refusal(&mesh).is_some() {
        return None;
    }
    let ids = |m: &Mesh| m.tri_face.iter().copied().collect::<std::collections::BTreeSet<_>>();
    (ids(&mesh) == ids(original)).then_some(mesh)
}

/// `mesh` with its faces' outlines and flat faces thinned until it has no more than
/// [`MAX_TRIANGLES`] triangles, by the least of [`THINNING`] that gets there (`None`: none does).
/// The faces, their colours' keys and the edges' faces are the ones the body has.
fn thinned(mesh: &Mesh, planar: &dyn Fn(u32) -> Option<bool>) -> Option<Mesh> {
    solidcraft_kernel::tessellate::thin_mesh_to_fit(mesh, MAX_TRIANGLES, &THINNING, planar, &|candidate: &Mesh| refusal(candidate).is_none())
}

/// The thinnest and the widest the points are across, measured along the three axes, the six
/// face diagonals and the four body diagonals, so a stick lying diagonally is found too.
fn widths(points: &[Vec3]) -> (f64, f64) {
    let mut directions = vec![Vec3::X, Vec3::Y, Vec3::Z];
    for (a, b) in [(Vec3::X, Vec3::Y), (Vec3::Y, Vec3::Z), (Vec3::Z, Vec3::X)] {
        directions.extend([a + b, a - b]);
    }
    directions.extend([Vec3::new(1.0, 1.0, 1.0), Vec3::new(1.0, 1.0, -1.0), Vec3::new(1.0, -1.0, 1.0), Vec3::new(-1.0, 1.0, 1.0)]);
    let (mut thinnest, mut widest) = (f64::INFINITY, 0.0_f64);
    for d in directions.into_iter().filter_map(|d| d.normalized()) {
        let (lo, hi) =
            points.iter().map(|p| p.dot(d)).filter(|x| x.is_finite()).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)));
        let width = if hi >= lo { hi - lo } else { 0.0 };
        thinnest = thinnest.min(width);
        widest = widest.max(width);
    }
    (thinnest, widest)
}

fn rgb(c: &Value) -> Option<[u8; 3]> {
    let a = c.as_array()?;
    let ch = |i: usize| a.get(i).and_then(Value::as_u64).and_then(|x| u8::try_from(x).ok());
    Some([ch(0)?, ch(1)?, ch(2)?])
}

/// The 16-bit numbers of a stored list, at most `cap` of them (`None`: missing, not numbers of
/// that kind, or over the cap). A list is plain numbers; one an older build stored as base64 text
/// (little-endian words) still reads.
fn numbers<T: TryFrom<i64> + Word>(v: &Value, key: &str, cap: usize) -> Option<Vec<T>> {
    match v.get(key)? {
        Value::Array(list) if list.len() <= cap => list.iter().map(|n| T::try_from(n.as_i64()?).ok()).collect(),
        Value::String(text) if text.len() <= (cap * 2).div_ceil(3) * 4 => {
            let bytes = solidcraft_engine::doc::canvas::base64_decode(text)?;
            Some(bytes.as_chunks::<2>().0.iter().map(|b| T::from_le(*b)).collect())
        }
        _ => None,
    }
}

/// A 16-bit word as an older build stored it, little-endian.
trait Word {
    fn from_le(bytes: [u8; 2]) -> Self;
}
impl Word for i16 {
    fn from_le(bytes: [u8; 2]) -> Self {
        i16::from_le_bytes(bytes)
    }
}
impl Word for u16 {
    fn from_le(bytes: [u8; 2]) -> Self {
        u16::from_le_bytes(bytes)
    }
}

/// The stored form of `mesh`, centred and scaled to longest side 2, in whole 1/10000s. Each
/// list is plain 16-bit numbers: `v` the points (x, y, z), `t` three point indices per triangle, `f` each triangle's B-rep
/// face, `e` the points of every edge one after another with `en` the count of each, and `ef`
/// the two faces each edge bounds ([`NO_FACE`]: none). `None` when the mesh is empty or flat to
/// a point, or has a face number too large to store.
fn snapshot(name: &str, mesh: &Mesh, colour: Option<[u8; 3]>, faces: &BTreeMap<u32, [u8; 3]>) -> Option<Value> {
    let b = mesh.bounds();
    if b.is_empty() {
        return None;
    }
    let size = b.max - b.min;
    let half = size.x.max(size.y).max(size.z) * 0.5;
    if !half.is_finite() || half <= 0.0 {
        return None;
    }
    let centre = b.center();
    let unit = |x: f64| (x.round().clamp(-UNIT, UNIT)) as i16;
    let q = |p: Vec3| {
        let d = (p - centre) / half * UNIT;
        [unit(d.x), unit(d.y), unit(d.z)]
    };
    let mut index: HashMap<[i16; 3], u16> = HashMap::new();
    let (mut v, mut t, mut f) = (Vec::new(), Vec::new(), Vec::new());
    for (i, tri) in mesh.triangles.iter().enumerate().take(MAX_TRIANGLES) {
        let Some(p) = mesh.tri(tri) else { continue };
        for p in p {
            let k = q(p);
            let id = match index.get(&k) {
                Some(id) => *id,
                None => {
                    let id = u16::try_from(index.len()).ok()?;
                    index.insert(k, id);
                    v.extend(k);
                    id
                }
            };
            t.push(id);
        }
        f.push(u16::try_from(mesh.tri_face.get(i).copied().unwrap_or(0)).ok().filter(|f| *f != NO_FACE)?);
    }
    let (mut e, mut en, mut ef) = (Vec::new(), Vec::new(), Vec::new());
    for (i, line) in mesh.edges.iter().enumerate().take(MAX_EDGES) {
        if mesh.seams.get(i) == Some(&true) || mesh.smooth_edges.get(i) == Some(&true) || e.len() / 3 + line.len() > MAX_EDGE_POINTS {
            continue;
        }
        e.extend(line.iter().flat_map(|p| q(*p)));
        en.push(line.len());
        let bounds = mesh.edge_faces.get(i).map(Vec::as_slice).unwrap_or_default();
        ef.extend((0..2).map(|j| bounds.get(j).and_then(|f| u16::try_from(*f).ok()).unwrap_or(NO_FACE)));
    }
    let fc: Vec<Value> = faces.iter().map(|(f, c)| json!([f, c[0], c[1], c[2]])).collect();
    Some(json!({
        "name": name,
        "v": v,
        "t": t,
        "f": f,
        "e": e,
        "en": en,
        "ef": ef,
        "c": colour,
        "fc": fc,
    }))
}

/// The menu a right-click on the view navigator opens: Axes and Custom, the current one
/// marked, the Position and Size submenus, then Home. Custom opens the Custom View Navigator panel,
/// which sets it on OK.
pub(crate) fn menu_items(app: &SolveApp) -> Vec<Item> {
    let mut items: Vec<Item> = NavigatorStyle::ALL
        .into_iter()
        .map(|style| {
            let (label, icon) = match style {
                NavigatorStyle::Axes => (tr!(app, "prefs.axes"), "origin"),
                NavigatorStyle::Custom => (solidcraft_ui_text::tr_label("Custom"), "body"),
            };
            act("ui.navigatorStyle", label, icon).with(json!({ "style": style })).key(if app.preferences.navigation.navigator_style == style {
                "current"
            } else {
                ""
            })
        })
        .collect();
    // Which corner of the 3D view shows the navigator (#28233): Top left, Top right (default),
    // Bottom left, Bottom right.
    let mut position = act("ui.navigatorPositionMenu", tr!(app, "navbar.custom.position"), "move");
    position.children = NavigatorPosition::ALL
        .into_iter()
        .map(|corner| {
            act("ui.navigatorPosition", app.tr_by_id(corner.label_id()), "move")
                .with(json!({ "position": corner }))
                .key(if app.preferences.navigator_position == corner { "current" } else { "" })
        })
        .collect();
    // How large it is drawn (#38988): Small, Normal (default), Large, Extra large.
    let mut size = act("ui.navigatorSizeMenu", tr!(app, "navbar.custom.size"), "scale");
    size.children = NavigatorSize::ALL
        .into_iter()
        .map(|step| {
            act("ui.navigatorSize", app.tr_by_id(step.label_id()), "scale")
                .with(json!({ "size": step }))
                .key(if app.preferences.navigator_size == step { "current" } else { "" })
        })
        .collect();
    items.push(Item::sep());
    items.push(position);
    items.push(size);
    // The design's own Home view (#19972): the camera as it is now, and back to the iso view.
    items.push(Item::sep());
    items.push(act("ui.setHome", "Set Current View as Home", "home"));
    items.push(crate::context_menu::cmd(app, "view.reset_home", "Reset Home View"));
    items
}

/// Make the camera as it is now the design's Home view (`view.set_home`).
pub(crate) fn set_home(app: &mut SolveApp) {
    let done =
        serde_json::to_value(app.cam.captured()).map_err(|e| e.to_string()).and_then(|camera| app.run("view.set_home", json!({ "camera": camera })));
    if let Err(e) = done {
        app.set_status(e, true);
    }
}

/// A menu pick: Axes at once; Custom opens its panel, as the toolbar would.
pub(crate) fn pick_style(app: &mut SolveApp, style: NavigatorStyle) {
    if style == NavigatorStyle::Custom {
        app.start("view.navigator");
    } else if let Err(e) = app.run("view.navigator", json!({ "style": style })) {
        app.set_status(e, true);
    }
}

/// Draw body `name` of the open design as the gizmo (`None`: no body, the signed axes again).
fn set_body(app: &mut SolveApp, name: Option<&str>) -> Result<(), String> {
    let shape = match name {
        None => None,
        Some(name) => Some(snapshot_of(&app.session, name).map_err(|reason| solidcraft_ui_text::tr_by_id(reason).to_string())?),
    };
    app.view_gizmo.set(shape);
    Ok(())
}

/// The snapshot of body `name`, or why it can't be the navigator (a message id).
fn snapshot_of(session: &solidcraft_engine::Session, name: &str) -> Result<Shape, &'static str> {
    Shape::of_named_body(session, name)
}

/// `view.navigator`, after the engine checked its parameters: set what it names, then reply with
/// the whole navigator. A refused body changes nothing.
pub(crate) fn command(app: &mut SolveApp, v: &Value) -> Result<Value, String> {
    let field = |key: &str| v.get(key).filter(|x| !x.is_null()).cloned();
    let style: Option<NavigatorStyle> = field("style").map(serde_json::from_value).transpose().map_err(|e| e.to_string())?;
    let texture: Option<NavigatorTexture> = field("texture").map(serde_json::from_value).transpose().map_err(|e| e.to_string())?;
    match v.get("body") {
        None => {}
        Some(Value::Null) => set_body(app, None)?,
        Some(Value::String(name)) => set_body(app, Some(name))?,
        Some(_) => return Err("`body` must be a body name or null".into()),
    }
    let p = &mut app.preferences;
    if let Some(style) = style {
        p.navigation.navigator_style = style;
    }
    if let Some(texture) = texture {
        p.navigation.navigator_texture = texture;
    }
    if let Some(on) = field("arrows").and_then(|x| x.as_bool()) {
        p.navigation.navigator_arrows = on;
    }
    if let Some(on) = field("home").and_then(|x| x.as_bool()) {
        p.navigation.navigator_home = on;
    }
    Ok(json!({
        "style": p.navigation.navigator_style,
        "body": app.view_gizmo.shape.as_ref().map(|s| s.name.clone()),
        "texture": p.navigation.navigator_texture,
        "arrows": p.navigation.navigator_arrows,
        "home": p.navigation.navigator_home,
    }))
}

/// The custom navigator's texture, arrows and Home, as a settings profile keeps them.
pub(crate) fn profile_settings(app: &SolveApp) -> Value {
    let p = &app.preferences;
    json!({"texture": p.navigation.navigator_texture, "arrows": p.navigation.navigator_arrows, "home": p.navigation.navigator_home})
}

/// A profile's navigator settings cut down to the ones this version reads.
pub(crate) fn checked_profile_settings(v: &Value) -> Value {
    let mut out = serde_json::Map::new();
    if let Some(t) = v.get("texture").filter(|t| serde_json::from_value::<NavigatorTexture>((*t).clone()).is_ok()) {
        out.insert("texture".into(), t.clone());
    }
    for key in ["arrows", "home"] {
        if let Some(on) = v.get(key).and_then(Value::as_bool) {
            out.insert(key.into(), json!(on));
        }
    }
    Value::Object(out)
}

/// Apply a profile's (checked) navigator settings; a missing one keeps its current value.
pub(crate) fn apply_profile_settings(app: &mut SolveApp, v: &Value) {
    let p = &mut app.preferences;
    if let Some(t) = v.get("texture").and_then(|t| serde_json::from_value(t.clone()).ok()) {
        p.navigation.navigator_texture = t;
    }
    if let Some(on) = v.get("arrows").and_then(Value::as_bool) {
        p.navigation.navigator_arrows = on;
    }
    if let Some(on) = v.get("home").and_then(Value::as_bool) {
        p.navigation.navigator_home = on;
    }
}

/// The Custom View Navigator panel's settings; its body is the panel's selection input.
#[derive(Clone, Debug)]
pub struct Form {
    pub texture: NavigatorTexture,
    pub arrows: bool,
    pub home: bool,
    /// The picked body and its snapshot (or why it can't be the navigator), which the navigator
    /// previews while the panel is open.
    preview: Option<(String, Result<Shape, &'static str>)>,
}

/// The panel opened by `view.navigator` from the toolbar or the navigator's menu, filled with
/// the navigator as it is (its body picked when the open design has that very body, not just one
/// of the same name, so OK on a changed texture keeps the body).
pub(crate) fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == "view.navigator").then(|| {
        let mut body = SelInput::new("Body", BODIES, false);
        if let Some(shape) = &app.view_gizmo.shape
            && Shape::of_body(&app.session, &shape.name).is_some_and(|own| own.to_json() == app.view_gizmo.stored())
        {
            body.items.push(Sel::Body { name: shape.name.clone() });
        }
        let p = &app.preferences;
        (
            Kind::ViewNavigator(Form {
                texture: p.navigation.navigator_texture,
                arrows: p.navigation.navigator_arrows,
                home: p.navigation.navigator_home,
                preview: None,
            }),
            vec![body],
        )
    })
}

/// The body picked in the panel.
fn picked(inputs: &[SelInput]) -> Option<&str> {
    inputs.first()?.items.iter().find_map(|s| match s {
        Sel::Body { name } => Some(name.as_str()),
        _ => None,
    })
}

/// The panel's rows under its body input: why a picked body can't be the navigator, the
/// texture, the arrows and Home.
pub(crate) fn rows(app: &SolveApp, host: &mut impl crate::dialogs::tool_body::ToolBody, form: &mut Form, inputs: &[SelInput]) {
    let body = picked(inputs);
    if form.preview.as_ref().map(|(name, _)| name.as_str()) != body {
        form.preview = body.map(|name| (name.to_string(), snapshot_of(&app.session, name)));
    }
    use crate::tool_form::Field;
    let mut fields = Vec::new();
    if let Some((_, Err(reason))) = &form.preview {
        fields.push(Field::error_status("view_gizmo_refused", solidcraft_ui_text::tr_by_id(reason)));
    }
    let mut modeled = form.texture == NavigatorTexture::Modeled;
    fields.extend([
        Field::binary("texture", tr!("view_gizmo.texture"), &mut modeled, [tr!("view_gizmo.themed"), solidcraft_ui_text::tr_label("Modeled")]),
        Field::toggle("arrows", tr!("view_gizmo.arrows"), &mut form.arrows).target("view_gizmo:arrows"),
        Field::toggle("home", tr!("view_gizmo.home"), &mut form.home).target("view_gizmo:home"),
        Field::hint("view_gizmo_note", tr!("view_gizmo.note")),
    ]);
    host.show(fields);
    form.texture = if modeled { NavigatorTexture::Modeled } else { NavigatorTexture::Themed };
}

/// OK: the custom navigator with the panel's body (or the one it has), texture, arrows and Home.
pub(crate) fn run_dialog(app: &mut SolveApp, form: &Form, inputs: &[SelInput]) -> Result<(), String> {
    if let Some((_, Err(reason))) = &form.preview {
        return Err(solidcraft_ui_text::tr_by_id(reason).to_string());
    }
    let mut params = json!({"style": NavigatorStyle::Custom, "texture": form.texture, "arrows": form.arrows, "home": form.home});
    if let (Some(body), Some(o)) = (picked(inputs), params.as_object_mut()) {
        o.insert("body".into(), json!(body));
    }
    app.run("view.navigator", params).map(|_| ())
}

/// What the navigator shows now: while the Custom View Navigator panel is open, the custom
/// navigator as the panel stands (its picked body, else the kept one); otherwise as set.
pub(crate) struct Shown {
    pub style: NavigatorStyle,
    pub shape: Option<Shape>,
    pub texture: NavigatorTexture,
    pub arrows: bool,
    pub home: bool,
}

/// The navigator the view lays out for: Custom stands as the signed axes until a body is chosen.
pub(crate) fn style(app: &SolveApp) -> NavigatorStyle {
    match app.preferences.navigation.navigator_style {
        NavigatorStyle::Custom if app.view_gizmo.shape.is_none() => NavigatorStyle::Axes,
        style => style,
    }
}

pub(crate) fn shown(app: &SolveApp) -> Shown {
    let p = &app.preferences;
    match app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::ViewNavigator(form)) => Shown {
            style: NavigatorStyle::Custom,
            shape: match &form.preview {
                Some((_, Ok(shape))) => Some(shape.clone()),
                _ => app.view_gizmo.shape.clone(),
            },
            texture: form.texture,
            arrows: form.arrows,
            home: form.home,
        },
        _ => Shown {
            style: p.navigation.navigator_style,
            shape: app.view_gizmo.shape.clone(),
            texture: p.navigation.navigator_texture,
            arrows: p.navigation.navigator_arrows,
            home: p.navigation.navigator_home,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_mesh() -> Arc<Mesh> {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 40, "width": 20, "height": 10})).unwrap();
        s.world_state().unwrap().bodies[0].mesh()
    }

    #[test]
    fn a_body_at_the_aspect_limit_is_still_accepted_once_packed() {
        let bar = |thin: f64| {
            let mut s = solidcraft_engine_app::session();
            s.execute("solid.box", &json!({"length": 50, "width": thin, "height": thin})).unwrap();
            // Turned 45 degrees about its length, so the packing rounds its thin widths.
            let mut mesh = (*s.world_state().unwrap().bodies[0].mesh()).clone();
            let r = std::f64::consts::FRAC_1_SQRT_2;
            for p in &mut mesh.positions {
                *p = Vec3::new(p.x, r * (p.y - p.z), r * (p.y + p.z));
            }
            Shape::of("Bar", &mesh, None, &BTreeMap::new())
        };
        assert!(bar(10.0001).is_some(), "just inside 5:1 stays inside after packing");
        assert!(bar(9.9).is_none(), "clearly past 5:1 is still refused");
    }

    #[test]
    fn snapshots_round_trip_at_the_same_size_whatever_the_body() {
        let m = box_mesh();
        let shape = Shape::of("Body1", &m, Some([200, 30, 40]), &BTreeMap::from([(2, [0, 128, 255])])).unwrap();
        let b = shape.mesh.bounds();
        let size = b.max - b.min;
        assert!((size.x.max(size.y).max(size.z) - 2.0).abs() < 1e-3, "longest side 2: {size:?}");
        assert!(b.center().len() < 1e-3);
        assert_eq!(shape.mesh.triangles.len(), m.triangles.len());
        assert_eq!(shape.mesh.edges.len(), 12);
        let again = Shape::from_json(&shape.to_json()).unwrap();
        assert_eq!(again.mesh.positions, shape.mesh.positions);
        assert_eq!(again.mesh.tri_face, shape.mesh.tri_face);
        assert_eq!(
            (again.colour_of(Some(2)), again.colour_of(Some(1)), again.colour_of(None)),
            (Some([0, 128, 255]), Some([200, 30, 40]), Some([200, 30, 40]))
        );
        // A box 25 times larger snapshots to the same shape.
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 1000, "width": 500, "height": 250})).unwrap();
        let big = Shape::of("Big", &s.world_state().unwrap().bodies[0].mesh(), None, &BTreeMap::new()).unwrap();
        let bb = big.mesh.bounds();
        assert!((bb.max - bb.min).dist(b.max - b.min) < 1e-3);
    }

    #[test]
    fn face_normals_are_the_planar_face_normals() {
        let shape = Shape::of("Body1", &box_mesh(), None, &BTreeMap::new()).unwrap();
        for tri in 0..shape.mesh.triangles.len() {
            let n = shape.face_normal(tri).unwrap();
            let axes = [n.x.abs(), n.y.abs(), n.z.abs()];
            assert!(axes.iter().any(|a| (a - 1.0).abs() < 1e-9), "{n:?}");
        }
    }

    /// The largest body a navigator stores, its lists full of the widest numbers, fits in a
    /// settings profile with room to spare.
    #[test]
    fn the_largest_stored_body_fits_in_a_profile() {
        let wide = |n: usize, x: i64| json!(vec![x; n]);
        let largest = json!({
            "name": "x".repeat(MAX_NAME),
            "v": wide(9 * MAX_TRIANGLES, -10_000),
            "t": wide(3 * MAX_TRIANGLES, 29_999),
            "f": wide(MAX_TRIANGLES, i64::from(NO_FACE - 1)),
            "e": wide(3 * MAX_EDGE_POINTS, -10_000),
            "en": wide(MAX_EDGES, 50_000),
            "ef": wide(2 * MAX_EDGES, i64::from(NO_FACE)),
            "c": [255, 255, 255],
            "fc": vec![json!([65_534, 255, 255, 255]); MAX_TRIANGLES],
        });
        let written = largest.to_string().len();
        assert!(written + (256 << 10) < crate::settings_profiles::MAX_PROFILE_BYTES, "{written} bytes");
    }

    /// A stored body is plain numbers, never base64 text; one an older build stored as base64
    /// (little-endian 16-bit words) reads the same.
    #[test]
    fn a_stored_body_is_plain_numbers_and_an_older_base64_one_still_reads() {
        let shape = Shape::of("Body1", &box_mesh(), None, &BTreeMap::new()).unwrap();
        let stored = shape.to_json();
        for key in ["v", "t", "f", "e", "ef"] {
            assert!(stored[key].is_array(), "{key}: {}", stored[key]);
        }
        let mut older = stored.clone();
        for (key, signed) in [("v", true), ("t", false), ("f", false), ("e", true), ("ef", false)] {
            let bytes: Vec<u8> = stored[key]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|n| if signed { (n.as_i64().unwrap() as i16).to_le_bytes() } else { (n.as_u64().unwrap() as u16).to_le_bytes() })
                .collect();
            older[key] = json!(solidcraft_engine::doc::canvas::base64_encode(&bytes));
        }
        let read = Shape::from_json(&older).unwrap();
        assert_eq!(read.mesh.triangles.len(), shape.mesh.triangles.len());
        assert_eq!(read.to_json(), stored, "read back, it stores as plain numbers again");
    }

    #[test]
    fn hostile_snapshots_never_panic() {
        let good = Shape::of("Body1", &box_mesh(), None, &BTreeMap::new()).unwrap().to_json();
        let words = |w: &[u16]| json!(w);
        let triangle = words(&[0, 0, 0, 1, 0, 0, 0, 1, 0]);
        let mut cases = vec![
            json!(null),
            json!({}),
            json!({"name": 3}),
            json!({"name": "x", "v": "", "t": "", "f": ""}),
            json!({"name": "x", "v": [0, 0, 0], "t": [0, 1, 2], "f": [0]}),
            json!({"name": "x", "v": "not base64!", "t": words(&[0, 1, 2]), "f": words(&[0])}),
            json!({"name": "x", "v": triangle, "t": words(&[0, 1, 99]), "f": ""}),
            json!({"name": "x", "v": triangle, "t": words(&[0, 1]), "f": words(&[u16::MAX])}),
            json!({"name": "x", "v": "AAA", "t": words(&[0, 1, 2]), "f": words(&[0])}),
            json!({"name": "x", "v": triangle, "t": words(&[0, 1, 2]), "f": words(&[0]), "e": triangle, "en": [u64::MAX, 2], "ef": 7}),
            json!({"name": "x", "v": triangle, "t": words(&[0, 1, 2]), "f": words(&[0]), "e": "no", "en": ["no"], "ef": words(&[NO_FACE; 5])}),
            json!({"name": "x".repeat(10_000), "v": triangle, "t": words(&[0, 1, 2]), "f": words(&[0])}),
            json!({"name": "x", "v": triangle, "t": words(&[0, 1, 2]), "f": words(&[0]), "c": [300, -1, "r"], "fc": [[0], [1, 2], "no", [u64::MAX, 1, 2, 3]]}),
            // Readable, but the packer can't write them again: a face numbered NO_FACE, one point.
            json!({"name": "x", "v": triangle, "t": words(&[0, 1, 2]), "f": words(&[NO_FACE])}),
            json!({"name": "x", "v": words(&[0, 0, 0]), "t": words(&[0, 0, 0]), "f": words(&[0])}),
        ];
        let mut huge = good.clone();
        huge["t"] = json!(words(&vec![0; 3 * MAX_TRIANGLES + 3]));
        cases.push(huge);
        for c in &cases {
            if let Some(s) = Shape::from_json(c) {
                assert!(s.name.chars().count() <= MAX_NAME);
                assert!(s.mesh.triangles.len() <= MAX_TRIANGLES);
                for t in 0..s.mesh.triangles.len() {
                    let _ = s.face_normal(t);
                }
            }
            let mut state = State::default();
            state.load(Some(c));
            // A body that loads saves again, so a profile never carries a `null` body.
            assert_eq!(state.shape.is_some(), state.stored().is_object(), "{c}");
        }
        assert!(Shape::from_json(&json!({"name": "x", "v": [0, 0, 0], "t": [0, 1, 2], "f": [0]})).is_none());
        let mut damaged = good.clone();
        damaged["t"] = json!(words(&[0, 1, 2, 0, 1, 9999]));
        assert!(Shape::from_json(&damaged).is_none(), "one triangle past the points refuses the whole snapshot");
        let flat = json!({"name": "x", "v": words(&[0, 0, 0, 30000, 0, 0, 0, 30000, 0]), "t": words(&[0, 1, 2]), "f": words(&[0])});
        assert!(Shape::from_json(&flat).is_none(), "a stored sheet is refused as a picked one is");
        let mut over = good;
        over["t"] = json!(words(&vec![0; 3 * MAX_TRIANGLES + 3]));
        assert!(Shape::from_json(&over).is_none(), "more triangles than the limit are refused");
    }

    #[test]
    fn long_sticks_and_thin_sheets_are_refused_whichever_way_they_lie() {
        let mut s = solidcraft_engine_app::session();
        let mesh = |s: &mut solidcraft_engine::Session, params: Value| {
            s.execute("solid.box", &params).unwrap();
            s.world_state().unwrap().bodies.last().unwrap().mesh()
        };
        // A 4:2:1 block is fine; a 6:1:1 stick and a 6:6:1 sheet are not.
        assert_eq!(refusal(&mesh(&mut s, json!({"length": 40, "width": 20, "height": 10}))), None);
        assert_eq!(refusal(&mesh(&mut s, json!({"length": 60, "width": 10, "height": 10, "operation": "new"}))), Some("view_gizmo.too_thin"));
        assert_eq!(refusal(&mesh(&mut s, json!({"length": 60, "width": 60, "height": 10, "operation": "new"}))), Some("view_gizmo.too_thin"));
        // The same stick turned to lie along a diagonal: its bounding box is a cube.
        let mut stick = (*mesh(&mut s, json!({"length": 60, "width": 10, "height": 10, "operation": "new"}))).clone();
        let along = Vec3::new(1.0, 1.0, 1.0).normalized().unwrap();
        let side = Vec3::new(1.0, -1.0, 0.0).normalized().unwrap();
        let up = along.cross(side);
        for p in &mut stick.positions {
            *p = along * p.x + side * p.y + up * p.z;
        }
        assert_eq!(refusal(&stick), Some("view_gizmo.too_thin"));
        assert_eq!(refusal(&Mesh::default()), Some("view_gizmo.too_detailed"));
    }

    #[test]
    fn a_body_at_the_limit_fits_in_a_settings_profile_with_room_to_spare() {
        // A sphere close to the triangle limit: as many points as a smooth body has.
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.sphere", &json!({"radius": 10})).unwrap();
        let mesh = s.world_state().unwrap().bodies[0].mesh();
        let mut big = (*mesh).clone();
        while big.triangles.len() < MAX_TRIANGLES {
            let offset = u32::try_from(big.positions.len()).unwrap();
            let shift = Vec3::new(0.0, 0.0, 0.001 * big.triangles.len() as f64);
            big.positions.extend(mesh.positions.iter().map(|p| *p + shift));
            big.normals.extend(mesh.normals.iter().copied());
            big.triangles.extend(mesh.triangles.iter().map(|t| t.map(|i| i + offset)));
            big.tri_face.extend(mesh.tri_face.iter().copied());
        }
        // Exactly at the limit, however finely the sphere is meshed.
        big.triangles.truncate(MAX_TRIANGLES);
        big.tri_face.truncate(MAX_TRIANGLES);
        assert!(fits(&big), "{} triangles", big.triangles.len());
        let shape = Shape::of("Sphere", &big, Some([1, 2, 3]), &BTreeMap::new()).expect("a body under the limit snapshots");
        let bytes = shape.to_json().to_string().len();
        assert!(bytes < 400 * 1024, "{bytes} bytes for {} triangles", big.triangles.len());
    }

    /// Copies of a smooth sphere's mesh, each moved a little along z, until there are at least
    /// `at_least` triangles (cut to exactly `at_least` when `exactly`).
    fn replicated_sphere(at_least: usize, exactly: bool) -> Mesh {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.sphere", &json!({"radius": 10})).unwrap();
        let mesh = s.world_state().unwrap().bodies[0].mesh();
        let mut big = (*mesh).clone();
        while big.triangles.len() < at_least {
            let offset = u32::try_from(big.positions.len()).unwrap();
            let shift = Vec3::new(0.0, 0.0, 0.001 * big.triangles.len() as f64);
            big.positions.extend(mesh.positions.iter().map(|p| *p + shift));
            big.normals.extend(mesh.normals.iter().copied());
            big.triangles.extend(mesh.triangles.iter().map(|t| t.map(|i| i + offset)));
            big.tri_face.extend(mesh.tri_face.iter().copied());
        }
        if exactly {
            big.triangles.truncate(at_least);
            big.tri_face.truncate(at_least);
        }
        big
    }

    /// A 60 x 60 x 30 block drilled with 1.5 mm radius blind holes, 8 mm deep, in rows 4.5 mm
    /// apart in its top and then its bottom, until its display mesh has more than `want`
    /// triangles: the plain faces and the holes' rims have far more points than their shapes need,
    /// as in a body with engraved lettering.
    fn drilled_block(h: &mut crate::scenario::Harness, want: usize) -> (String, Arc<Mesh>) {
        h.app.run("solid.box", json!({"length": 60, "width": 60, "height": 30})).unwrap();
        let mesh = |h: &crate::scenario::Harness| h.app.session.world_state().unwrap().bodies[0].mesh();
        let b = mesh(h).bounds();
        let name = h.app.session.world_state().unwrap().bodies[0].name.clone();
        let mut cuts = 0_u32;
        'drilling: for z in [b.max.z - 8.0, b.min.z - 12.0] {
            for i in 0..12 {
                for j in 0..12 {
                    let (x, y) = (b.min.x + 4.0 + 4.5 * f64::from(i), b.min.y + 4.0 + 4.5 * f64::from(j));
                    h.app
                        .run("solid.cylinder", json!({"base": [x, y, z], "axis": [0, 0, 1], "radius": 1.5, "height": 20, "operation": "cut"}))
                        .unwrap();
                    cuts += 1;
                    if cuts.is_multiple_of(12) && mesh(h).triangles.len() > want {
                        break 'drilling;
                    }
                }
            }
        }
        (name, mesh(h))
    }

    #[test]
    fn engraved_words_on_all_six_sides_fit_the_custom_navigator() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":40,"width":40,"height":40,"body_name":"Cube"})).unwrap();
        let center = h.app.session.world_state().unwrap().bodies[0].mesh().bounds().center();
        // A single short label can fit already. Round all twelve edges and engrave
        // three lines of each word so that the actual navigator mesh exceeds the cap.
        let triple = |p: Vec3| [p.x, p.y, p.z];
        let mut edges = Vec::new();
        for a in [-20.0, 20.0] {
            for b in [-20.0, 20.0] {
                for p in [Vec3::new(a, b, 0.0), Vec3::new(a, 0.0, b), Vec3::new(0.0, a, b)] {
                    edges.push(triple(center + p));
                }
            }
        }
        h.app.run("solid.fillet", json!({"radius":4,"edges":edges})).unwrap();
        for (text, x, y) in [
            ("TOP", Vec3::X, Vec3::Y),
            ("BOTTOM", Vec3::X, -Vec3::Y),
            ("FRONT", Vec3::X, Vec3::Z),
            ("BACK", -Vec3::X, Vec3::Z),
            ("LEFT", -Vec3::Y, Vec3::Z),
            ("RIGHT", Vec3::Y, Vec3::Z),
        ] {
            let plane = json!({"origin":triple(center + x.cross(y)*20.0),"x_dir":triple(x),"y_dir":triple(y)});
            h.app.run("sketch.create", json!({"plane":plane})).unwrap();
            let sketch = h.app.session.active_sketch.unwrap();
            let words = [text; 3].join("\n");
            h.app.run("sketch.text", json!({"at":[0,-2.5],"text":words,"height":3,"align":"center"})).unwrap();
            let n = h.app.session.world_state().unwrap().sketch(sketch).unwrap().profiles.len();
            let profiles = (0..n).find_map(|i| crate::sketch_text::text_profiles(&h.app.session, sketch, i)).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            h.app.run("solid.extrude", json!({"sketch":sketch,"profiles":profiles,"operation":"cut","distance":1,"direction":"negative"})).unwrap();
        }
        let mesh = h.app.session.world_state().unwrap().bodies[0].mesh();
        assert!(mesh.triangle_count() > MAX_TRIANGLES, "{} display triangles", mesh.triangle_count());
        h.app.run("view.navigator", json!({"body":"Cube","style":"custom"})).unwrap();
        let shape = h.app.view_gizmo.shape.as_ref().unwrap();
        assert!(shape.mesh.triangles.len() <= MAX_TRIANGLES);
        let faces = |m: &Mesh| m.tri_face.iter().copied().collect::<std::collections::BTreeSet<_>>();
        assert_eq!(faces(&shape.mesh), faces(&mesh));
    }

    /// A body over 10,000 triangles whose faces were meshed far finer than they need (a drilled
    /// block here; a view cube with engraved lettering for the user who found it) is no longer
    /// refused: its outlines lose their collinear points and its flat faces are triangulated
    /// again, so it fits. Every face stays with its colour, the outline stays within a thousandth
    /// of the body's size, and `view.navigator` takes it.
    #[test]
    fn a_body_over_the_triangle_limit_is_thinned_to_fit_and_keeps_its_faces_colours_and_outline() {
        let mut h = crate::scenario::Harness::new();
        let (name, mesh) = drilled_block(&mut h, 12_000);
        let before = mesh.triangles.len();
        assert!(before > 12_000, "{before} triangles in the drilled block");
        assert!(!fits(&mesh), "over the limit as it is");
        let faces: std::collections::BTreeSet<u32> = mesh.tri_face.iter().copied().collect();
        let colours: BTreeMap<u32, [u8; 3]> = faces.iter().take(5).enumerate().map(|(k, f)| (*f, [10 + 40 * k as u8, 20, 200])).collect();

        let started = std::time::Instant::now();
        let shape = Shape::of("Drilled", &mesh, Some([9, 9, 9]), &colours).expect("a body this redundant is thinned to fit");
        let took = started.elapsed();
        eprintln!(
            "navigator thinning: {before} triangles, {} faces -> {} triangles, {} edges, in {took:?} ({} edge points)",
            faces.len(),
            shape.mesh.triangles.len(),
            shape.mesh.edges.len(),
            shape.mesh.edges.iter().map(Vec::len).sum::<usize>(),
        );
        assert!(shape.mesh.triangles.len() <= MAX_TRIANGLES, "{} triangles", shape.mesh.triangles.len());
        assert!(shape.mesh.triangles.len() < before);

        // Every face is still there, with its colour; the rest are the body's.
        let kept: std::collections::BTreeSet<u32> = shape.mesh.tri_face.iter().copied().collect();
        assert_eq!(kept, faces, "no face is lost");
        for (face, colour) in &colours {
            assert_eq!(shape.colour_of(Some(*face)), Some(*colour), "face {face}");
        }
        assert_eq!(shape.colour_of(None), Some([9, 9, 9]));

        // The outline is within the largest tolerance (a thousandth of the longest side, which is
        // 2 once packed) and the packing's rounding of every edge the body has.
        let b = mesh.bounds();
        let size = b.max - b.min;
        let half = size.x.max(size.y).max(size.z) * 0.5;
        let segments: Vec<(Vec3, Vec3)> = shape.mesh.edges.iter().flat_map(|line| line.windows(2).map(|w| (w[0], w[1]))).collect();
        assert!(!segments.is_empty());
        let distance = |p: Vec3| {
            segments
                .iter()
                .map(|(a, b)| {
                    let d = *b - *a;
                    let along = d.dot(d);
                    let t = if along > 0.0 { ((p - *a).dot(d) / along).clamp(0.0, 1.0) } else { 0.0 };
                    (p - (*a + d * t)).len()
                })
                .fold(f64::INFINITY, f64::min)
        };
        let mut worst = 0.0_f64;
        for (i, line) in mesh.edges.iter().enumerate() {
            if mesh.seams.get(i) == Some(&true) || mesh.smooth_edges.get(i) == Some(&true) {
                continue;
            }
            for p in line {
                worst = worst.max(distance((*p - b.center()) / half));
            }
        }
        eprintln!("navigator thinning: the outline is at most {worst} from the body's, in a body 2 across");
        assert!(worst <= 2.0 * 1e-3 + 3e-4, "{worst}");

        // From the design (which knows its planes) and through the command.
        let exact = Shape::of_body(&h.app.session, &name).expect("the same body from its design");
        assert!(exact.mesh.triangles.len() <= MAX_TRIANGLES, "{}", exact.mesh.triangles.len());
        let reply = h.app.run("view.navigator", json!({"body": name})).expect("view.navigator takes a body that thins to fit");
        assert_eq!(reply["body"], json!(name));
        let set = h.app.view_gizmo.shape.as_ref().expect("the navigator has its body");
        assert!(set.mesh.triangles.len() <= MAX_TRIANGLES);
        assert!(Shape::from_json(&h.app.view_gizmo.stored()).is_some(), "and it is kept and read back");
    }

    /// A body within the limit is snapshotted exactly as it always was: nothing is thinned.
    #[test]
    fn a_body_within_the_limit_is_snapshotted_exactly_as_before() {
        let colours = BTreeMap::from([(2, [4, 5, 6])]);
        for mesh in [(*box_mesh()).clone(), replicated_sphere(MAX_TRIANGLES, true)] {
            let shape = Shape::of("Body", &mesh, Some([1, 2, 3]), &colours).expect("fits");
            let before = Shape::from_json(&snapshot("Body", &mesh, Some([1, 2, 3]), &colours).unwrap()).unwrap();
            assert_eq!(shape.to_json(), before.to_json());
            assert_eq!(shape.mesh.positions, before.mesh.positions);
            assert_eq!(shape.mesh.triangles.len(), mesh.triangles.len(), "every triangle, none merged");
            assert_eq!(shape.mesh.tri_face, mesh.tri_face);
        }
    }

    /// A body that cannot be brought to the limit (smooth surfaces have no points to take out) is
    /// refused as before.
    #[test]
    fn a_body_that_cannot_be_thinned_to_fit_is_refused_as_before() {
        let big = replicated_sphere(MAX_TRIANGLES + 1, false);
        assert!(big.triangles.len() > MAX_TRIANGLES);
        assert_eq!(refusal(&big), Some("view_gizmo.too_detailed"));
        assert!(Shape::of("Spheres", &big, None, &BTreeMap::new()).is_none());
    }

    #[test]
    fn a_right_click_anywhere_on_the_navigator_offers_axes_and_custom() {
        use crate::context_menu::{Target, items};
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10})).unwrap();
        h.frames(2);
        let design = h.app.session.doc.to_json();
        for (from, pick, to) in [("axes", "Axes", NavigatorStyle::Axes)] {
            h.call("ui.prefs", json!({"navigator_style": from}));
            h.frames(2);
            let outer = crate::scenario::rect_of("axis_view:outer").expect("the navigator is shown");
            // The middle, a corner of its box, and its Home button.
            let mut spots = vec![outer.center(), outer.left_bottom() + egui::vec2(3.0, -3.0)];
            spots.extend(crate::scenario::handle_at("navigator:control:home"));
            for at in spots {
                crate::context_menu::close(&mut h.app);
                h.call("ui.click", json!({"x": at.x, "y": at.y, "button": "right"}));
                assert_eq!(h.app.menu.target, Target::ViewGizmo, "{from} at {at:?}: the navigator's own menu");
                assert!(h.app.viewport.context_menu.is_some());
            }
            let rows = items(&h.app, &Target::ViewGizmo);
            let labels: Vec<_> = rows.iter().map(|r| r.label.as_str()).collect();
            // Test change: Set as (#6455) opens the navigator's menu, and Position (#28233) and Size (#38988) sit
            // between the types and Home.
            assert_eq!(
                labels,
                ["Set as", "", "Axes", "Custom", "", "Position", "Size", "", "Set Current View as Home", "Reset Home View"],
                "Set as, the two types, Position and Size, then Home"
            );
            let current: Vec<_> = rows.iter().filter(|i| i.shortcut == "current").collect();
            assert_eq!(current.len(), 1);
            assert_eq!(current[0].params.as_ref().map(|p| p["style"].clone()), Some(json!(from)));
            assert_eq!(h.call("ui.menuPick", json!({"item": pick}))["ok"], true, "{pick}");
            assert_eq!(h.app.preferences.navigation.navigator_style, to, "Axes applies at once");
            assert!(h.app.dialog.is_none());
        }
        assert_eq!(h.app.session.doc.to_json(), design);
        assert!(!h.app.session.has_selection(), "a right-click on the navigator selects nothing");
    }

    /// #28233: right-clicking the navigator offers Position (Top left, Top right, Bottom left,
    /// Bottom right) and picking a corner moves the navigator and persists across restarts.
    #[test]
    fn the_navigator_menu_moves_the_navigator_to_each_corner() {
        use crate::context_menu::{Target, items};
        let mut h = crate::scenario::Harness::new();
        h.call("ui.resize", json!({"width": 1280, "height": 720}));
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10})).unwrap();
        h.settle();

        let open_menu = |h: &mut crate::scenario::Harness| {
            crate::context_menu::close(&mut h.app);
            let c = crate::scenario::rect_of("axis_view:outer").expect("the navigator is shown").center();
            h.call("ui.click", json!({"x": c.x, "y": c.y, "button": "right"}));
            assert_eq!(h.app.menu.target, Target::ViewGizmo);
        };

        let rows = items(&h.app, &Target::ViewGizmo);
        let position = rows.iter().find(|r| r.label == "Position").expect("Position submenu");
        let corner_labels: Vec<_> = position.children.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(corner_labels, ["Top left", "Top right", "Bottom left", "Bottom right"]);
        assert_eq!(
            position.children.iter().find(|c| c.shortcut == "current").map(|c| c.label.as_str()),
            Some("Top right"),
            "Top right is marked current by default"
        );

        let mut centers = Vec::new();
        for (label, expected) in [
            ("Top left", NavigatorPosition::TopLeft),
            ("Top right", NavigatorPosition::TopRight),
            ("Bottom left", NavigatorPosition::BottomLeft),
            ("Bottom right", NavigatorPosition::BottomRight),
        ] {
            open_menu(&mut h);
            assert_eq!(h.call("ui.menuPick", json!({"item": label}))["ok"], true, "pick {label}");
            h.settle();
            assert_eq!(h.app.preferences.navigator_position, expected);
            let rows = items(&h.app, &Target::ViewGizmo);
            let position = rows.iter().find(|r| r.label == "Position").expect("Position submenu");
            assert_eq!(position.children.iter().find(|c| c.shortcut == "current").map(|c| c.label.as_str()), Some(label));
            let mut restored = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
            restored.load_prefs(&h.app.prefs());
            assert_eq!(restored.preferences.navigator_position, expected, "{label} persists across restart");
            centers.push(crate::scenario::rect_of("axis_view:outer").expect("navigator rect").center());
        }
        assert!(centers[0].x < centers[1].x, "Top left is left of Top right");
        assert!(centers[2].x < centers[3].x, "Bottom left is left of Bottom right");
        assert!(centers[0].y < centers[2].y, "Top left is above Bottom left");
        assert!(centers[1].y < centers[3].y, "Top right is above Bottom right");
    }

    /// #38988: the navigator's menu draws it Small, Normal, Large or Extra large at once, and the
    /// pick is kept across restarts.
    #[test]
    fn the_navigator_menu_sizes_the_navigator() {
        use crate::context_menu::{Target, items};
        let mut h = crate::scenario::Harness::new();
        h.call("ui.resize", json!({"width": 1280, "height": 720}));
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10})).unwrap();
        h.settle();
        let current = |h: &crate::scenario::Harness| {
            let rows = items(&h.app, &Target::ViewGizmo);
            let size = rows.into_iter().find(|r| r.label == "Size").expect("Size submenu");
            let labels: Vec<_> = size.children.iter().map(|c| c.label.clone()).collect();
            assert_eq!(labels, ["Small", "Normal", "Large", "Extra large"]);
            let current: Vec<_> = size.children.into_iter().filter(|c| c.shortcut == "current").map(|c| c.label).collect();
            assert_eq!(current.len(), 1, "one size is marked: {current:?}");
            current[0].clone()
        };
        assert_eq!(current(&h), "Normal");
        for (label, expected, side) in [
            ("Small", NavigatorSize::Small, 92.8),
            ("Large", NavigatorSize::Large, 174.0),
            ("Extra large", NavigatorSize::ExtraLarge, 232.0),
            ("Normal", NavigatorSize::Normal, 116.0),
        ] {
            crate::context_menu::close(&mut h.app);
            let c = crate::scenario::rect_of("axis_view:outer").expect("the navigator is shown").center();
            h.call("ui.click", json!({"x": c.x, "y": c.y, "button": "right"}));
            assert_eq!(h.app.menu.target, Target::ViewGizmo);
            assert_eq!(h.call("ui.menuPick", json!({"item": label}))["ok"], true, "pick {label}");
            h.settle();
            assert_eq!(h.app.preferences.navigator_size, expected);
            assert_eq!(current(&h), label);
            let drawn = crate::scenario::rect_of("axis_view:outer").expect("the navigator is shown").size();
            assert!((drawn - egui::Vec2::splat(side)).length() < 0.01, "{label}: {drawn:?}");
            let mut restored = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
            restored.load_prefs(&h.app.prefs());
            assert_eq!(restored.preferences.navigator_size, expected, "{label} persists across restart");
        }
    }

    /// The navigator's menu sets the camera as it is now as the design's Home view, and Home goes
    /// there instead of framing the model from the iso view, until Reset Home View (#19972).
    #[test]
    fn the_navigator_menu_sets_and_resets_the_home_view() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10})).unwrap();
        h.frames(2);
        let menu = |h: &mut crate::scenario::Harness| {
            crate::context_menu::close(&mut h.app);
            let c = crate::scenario::rect_of("axis_view:outer").expect("the navigator is shown").center();
            h.call("ui.click", json!({"x": c.x, "y": c.y, "button": "right"}));
        };
        let home = |h: &mut crate::scenario::Harness| {
            h.app.run("view.home", json!({})).unwrap();
            h.frames(30);
            h.app.cam
        };
        let framed = home(&mut h);
        menu(&mut h);
        let reset = crate::context_menu::items(&h.app, &crate::context_menu::Target::ViewGizmo);
        assert!(reset.iter().any(|i| i.label == "Reset Home View" && !i.enabled), "nothing to reset yet");

        h.app.cam.yaw = 1.1;
        h.app.cam.pitch = -0.4;
        h.app.cam.distance = 333.0;
        let chosen = h.app.cam;
        menu(&mut h);
        assert_eq!(h.call("ui.menuPick", json!({"item": "Set Current View as Home"}))["ok"], true);
        assert!(h.app.session.doc.home_view.is_some(), "kept with the design");
        h.app.cam.yaw = -2.0;
        let back = home(&mut h);
        assert_eq!((back.yaw, back.pitch, back.distance), (chosen.yaw, chosen.pitch, chosen.distance), "Home goes to the chosen view, not fitted");
        h.app.cam.yaw = -2.0;
        h.call("ui.view", json!({"view": "home"}));
        assert_eq!(
            (h.app.cam.yaw, h.app.cam.pitch, h.app.cam.distance),
            (chosen.yaw, chosen.pitch, chosen.distance),
            "the control channel's Home too"
        );

        menu(&mut h);
        assert_eq!(h.call("ui.menuPick", json!({"item": "Reset Home View"}))["ok"], true);
        assert!(h.app.session.doc.home_view.is_none());
        let again = home(&mut h);
        assert_eq!((again.yaw, again.pitch, again.distance), (framed.yaw, framed.pitch, framed.distance), "the iso view framing the model again");
    }

    #[test]
    fn custom_opens_a_panel_whose_ok_sets_the_navigator_and_cancel_leaves_it() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10})).unwrap();
        h.frames(2);
        let body = h.app.session.world_state().unwrap().bodies[0].name.clone();
        let open = |h: &mut crate::scenario::Harness| {
            let before = h.app.preferences.navigation.navigator_style;
            let c = crate::scenario::rect_of("axis_view:outer").unwrap().center();
            h.call("ui.click", json!({"x": c.x, "y": c.y, "button": "right"}));
            assert_eq!(h.call("ui.menuPick", json!({"item": "Custom"}))["ok"], true);
            h.frames(2);
            assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::ViewNavigator(_))), "the Custom View Navigator panel");
            assert_eq!(h.app.preferences.navigation.navigator_style, before, "nothing changes before OK");
        };
        // Pick the body as a click in the view would, turn Home off (it starts on) and pick Themed
        // (it starts Modeled).
        let fill = |h: &mut crate::scenario::Harness| {
            let d = h.app.dialog.as_mut().unwrap();
            d.inputs[0].items = vec![Sel::Body { name: body.clone() }];
            if let Kind::ViewNavigator(form) = &mut d.kind {
                assert!(form.home && form.arrows, "Home and the arrows start on");
                assert_eq!(form.texture, NavigatorTexture::Modeled, "the panel starts Modeled");
                form.home = false;
                form.texture = NavigatorTexture::Themed;
            }
            h.frames(2);
        };
        open(&mut h);
        fill(&mut h);
        assert!(crate::scenario::count_of("body_gizmo:faces").is_some_and(|n| n >= 3.0), "the navigator previews the picked body");
        assert!(crate::scenario::handle_at("navigator:control:home").is_none(), "and the panel's Home, off");
        assert!(crate::scenario::handle_at("navigator:control:left").is_some(), "with its arrows");
        h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_none());
        assert_eq!(h.app.preferences.navigation.navigator_style, NavigatorStyle::Axes, "Cancel keeps the axes");
        assert!(h.app.view_gizmo.shape.is_none() && h.app.preferences.navigation.navigator_home, "Cancel keeps Home on");

        let undo = h.app.session.undo.len();
        open(&mut h);
        fill(&mut h);
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_none());
        assert_eq!(h.app.preferences.navigation.navigator_style, NavigatorStyle::Custom);
        assert_eq!(h.app.view_gizmo.shape.as_ref().map(|s| s.name.as_str()), Some(body.as_str()));
        assert!(!h.app.preferences.navigation.navigator_home && h.app.preferences.navigation.navigator_arrows);
        assert_eq!(h.app.preferences.navigation.navigator_texture, NavigatorTexture::Themed);
        assert_eq!(h.app.session.undo.len(), undo, "the navigator is never part of the design");

        // Opened again, the panel starts from the navigator as it is.
        open(&mut h);
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.inputs[0].items, vec![Sel::Body { name: body.clone() }]);
        assert!(matches!(&d.kind, Kind::ViewNavigator(f) if !f.home && f.texture == NavigatorTexture::Themed));
    }

    #[test]
    fn the_body_is_kept_with_the_preferences_and_unreadable_ones_are_dropped() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10})).unwrap();
        let name = h.app.session.world_state().unwrap().bodies[0].name.clone();
        let reply = h.app.run("view.navigator", json!({"body": name})).unwrap();
        assert_eq!(reply["body"], json!(name), "{reply}");
        assert!(h.app.dialog.is_none(), "a programmatic call never opens the panel");
        let mut other = crate::scenario::Harness::new();
        other.app.load_prefs(&h.app.prefs());
        let kept = other.app.view_gizmo.shape.as_ref().expect("the body survives a restart");
        assert_eq!(kept.name, name);
        assert_eq!(kept.mesh.triangles.len(), h.app.view_gizmo.shape.as_ref().unwrap().mesh.triangles.len());
        let preselected = |app: &SolveApp| start(app, "view.navigator").map(|(_, inputs)| picked(&inputs).map(str::to_owned));
        assert_eq!(preselected(&h.app), Some(Some(name.clone())), "the panel picks the kept body in its own design");
        other.app.run("solid.box", json!({"length": 30, "width": 30, "height": 10})).unwrap();
        assert_eq!(other.app.session.world_state().unwrap().bodies[0].name, name);
        assert_eq!(preselected(&other.app), Some(None), "another design's body of the same name is not the kept one");
        assert!(h.app.run("view.navigator", json!({"body": "No such body"})).is_err());
        assert!(h.app.run("view.navigator", json!({"body": 3})).is_err());
        h.app.run("solid.box", json!({"length": 60, "width": 10, "height": 10, "operation": "new"})).unwrap();
        let stick = h.app.session.world_state().unwrap().bodies.last().unwrap().name.clone();
        assert!(h.app.run("view.navigator", json!({"body": stick})).is_err(), "a stick is refused");
        assert_eq!(h.app.view_gizmo.shape.as_ref().map(|s| s.name.clone()), Some(name), "a refused body changes nothing");
        assert_eq!(h.app.run("view.navigator", json!({"body": null})).unwrap()["body"], Value::Null);
        other.app.load_prefs(&json!({"view_gizmo": {"name": "x", "v": "broken"}}).to_string());
        assert!(other.app.view_gizmo.shape.is_none());
    }
}
