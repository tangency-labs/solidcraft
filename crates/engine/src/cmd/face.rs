//! Sketches made from a planar body face, so a face can be extruded like a profile (Extrude
//! with `face`, Press Pull). The face boundary is copied into a new sketch on the face: straight
//! edges become lines, circular edges circles or arcs, anything else a chain of lines.

use cad_values::{Vec2, Vec3};
use serde_json::{Value, json};
use solidcraft_doc::{EmbossFace, apply_point, mat_inverse, mat_mul};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::SketchPlane;

use crate::params::{bad, str_, vec3};
use crate::{Result, Session};

/// The outward normal of the planar body face at `p`.
pub(super) fn face_normal(s: &Session, p: Vec3) -> Option<Vec3> {
    face_normal_in(s, p, None)
}

/// Whether no face of `body` (any body when `None`) holds the point `p`, as a pick does: a point
/// off every face, not a curved one.
pub(super) fn no_face_at(s: &Session, p: Vec3, body: Option<&str>) -> bool {
    match face_at_in(s, p, body) {
        Ok(Some(hit)) => !hit.near(),
        Ok(None) => true,
        // Faces of several bodies equally near: a point that no tied body has a face at is on
        // none. Bodies touching flush hold the point on a face each, so that tie stays a face.
        Err(names) => {
            let st = s.model.state();
            names.iter().all(|n| match face_at_state(&st, p, Some(n.as_str())) {
                Ok(hit) => hit.is_none_or(|h| !h.near()),
                Err(_) => false,
            })
        }
    }
}

/// The outward normal of the planar face at `p` of `body` (any body when `None`); `None` for a
/// curved face.
pub(super) fn face_normal_in(s: &Session, p: Vec3, body: Option<&str>) -> Option<Vec3> {
    let hit = face_at_in(s, p, body).ok().flatten()?;
    if !hit.near() {
        return None;
    }
    face_normal_of(&s.model.state(), &hit)
}

/// The outward normal of the face `hit` names when it is planar: a B-rep face's from its exact
/// plane ([`exact_plane_normal`]), a mesh body's facet's from its first triangle, as a mesh body
/// has no exact faces.
fn face_normal_of(st: &solidcraft_doc::ModelState, hit: &FaceHit) -> Option<Vec3> {
    let b = st.body(&hit.body)?;
    if b.body.is_mesh() {
        return super::mesh::facet_normals(b, hit.face).first().copied();
    }
    exact_plane_normal(st, &hit.body, hit.face).flatten()
}

/// The outward normal of the planar face at `p`, for a command that takes only the face's plane. Where
/// faces of several bodies meet at `p` (bodies touching, a hidden one too), those in one plane give
/// it, `first`'s face before the others', and a curved one is passed over; planar faces in
/// different planes are refused with the bodies' names.
pub(super) fn target_face_normal(s: &Session, p: Vec3, first: Option<&str>) -> std::result::Result<Vec3, String> {
    let not_planar = || "the target face must be planar".to_string();
    let Err(mut bodies) = face_at_in(s, p, None) else { return face_normal(s, p).ok_or_else(not_planar) };
    // Stable: the others stay in model order.
    bodies.sort_by_key(|b| Some(b.as_str()) != first);
    let mut planar = bodies.iter().filter_map(|b| Some((b, face_normal_in(s, p, Some(b))?)));
    let (body, normal) = planar.next().ok_or_else(not_planar)?;
    match planar.find(|(_, n)| n.dist(normal) > 1e-9 && n.dist(-normal) > 1e-9) {
        None => Ok(normal),
        Some((other, _)) => {
            let at = [p.x, p.y, p.z].map(short_number).join(", ");
            Err(format!("the target point [{at}] is on faces of {body} and {other} in different planes: pick a point on one face only"))
        }
    }
}

/// The outward normal of face `f` of body `name` in `st` from the face's exact plane, as the
/// kernel gives it: `Some(None)` for a face that is not a plane ([`flat_normal`]). A blend or a
/// revolution the kernel finds flat (a disc a record keeps as a revolution) is a plane, as New
/// Sketch's picker takes it (`Body::sketch_plane_of_face`). `None` for a mesh body, which has no
/// exact faces (its triangles answer), and for no body of that name.
fn exact_plane_normal(st: &solidcraft_doc::ModelState, name: &str, f: u32) -> Option<Option<Vec3>> {
    let b = st.body(name)?;
    if b.body.is_mesh() {
        return None;
    }
    Some(flat_normal(b.body.sketch_plane_of_face(f as usize)))
}

/// A B-rep face's plane normal from the kernel's answer, `None` when it is not a plane. A face the
/// kernel stopped on before it decided (cancelled, re-entered or out of fuel) is not taken as a
/// plane either: only a blend or a revolution goes undecided.
fn flat_normal(plane: SketchPlane) -> Option<Vec3> {
    match plane {
        SketchPlane::Flat(plane) => Some(plane.normal()),
        SketchPlane::NotFlat | SketchPlane::Undecided => None,
    }
}

/// The outward normal of the planar face at the world point `p`: on the model as the view
/// places it (moved components where they are shown); `None` for a curved face.
pub(super) fn face_normal_world(s: &Session, p: Vec3) -> Option<Vec3> {
    let world = s.world_state().ok()?;
    let hit = face_at_state(&world, p, None).ok().flatten()?;
    if !hit.near() {
        return None;
    }
    face_normal_of(&world, &hit)
}

/// The body and outward normal of the mesh body's facet at the world point `p` of `st`; `None`
/// when the face there belongs to a B-rep body, or is not near `p`.
pub(crate) fn mesh_facet(st: &solidcraft_doc::ModelState, p: Vec3) -> Option<(String, Vec3)> {
    let hit = face_at_state(st, p, None).ok().flatten()?;
    let b = st.body(&hit.body)?;
    if !hit.near() || !b.body.is_mesh() {
        return None;
    }
    let normal = super::mesh::facet_normals(b, hit.face).first().copied();
    normal.map(|n| (hit.body, n))
}

/// Is the face at `p` of `body` (any body when `None`) planar (`None`: no face there)? A face
/// is planar when its exact surface is a plane; a mesh body's facet when its triangles all face
/// one way.
pub(super) fn face_is_planar(s: &Session, p: Vec3, body: Option<&str>) -> Option<bool> {
    let hit = face_at_in(s, p, body).ok().flatten()?;
    if !hit.near() {
        return None;
    }
    let st = s.model.state();
    if let Some(exact) = exact_plane_normal(&st, &hit.body, hit.face) {
        return Some(exact.is_some());
    }
    let ns = super::mesh::facet_normals(st.body(&hit.body)?, hit.face);
    let n0 = *ns.first()?;
    Some(ns.iter().all(|n| n.dot(n0) > 1.0 - 1e-6))
}

/// A face given to a command: a point `[x, y, z]` on it (or `{point}`), or its name as
/// `model.faces` lists it, looked up on `body` (any body without one). A name becomes a point on
/// that face, which the feature keeps like a picked one, so it also keeps the face's name.
/// The point is in the frame of the command's other picks: the component's own when
/// they were mapped into it, else the world's.
pub(super) fn face_ref(s: &Session, v: &Value, body: Option<&str>, cmd: &str) -> Result<Vec3> {
    match face_ref_form(v).map_err(|why| bad(cmd, why))? {
        FaceRefForm::Point(p) => Ok(p),
        FaceRefForm::Name(name) => {
            let st = if crate::frames::mapped() { s.model.state() } else { s.world_state()? };
            solidcraft_doc::naming::named_face_point(&st, body, name).map_err(|why| bad(cmd, why))
        }
    }
}

/// Resolve a single face on this exact model (placed or local). Unlike Offset Face,
/// Transform Face must know which owner's frame to use before interpreting the motion.
pub(crate) fn transform_face_owner<'a>(
    st: &'a solidcraft_doc::ModelState,
    face: &Value,
    body: Option<&str>,
) -> Result<&'a solidcraft_doc::ModelBody> {
    let cmd = "solid.transform_face";
    let point = match face_ref_form(face).map_err(|why| bad(cmd, why))? {
        FaceRefForm::Name(name) => {
            let hit = solidcraft_doc::naming::locate_one(st, body, name).map_err(|why| bad(cmd, why))?;
            return st.bodies.get(hit.body).ok_or_else(|| bad(cmd, format!("no face is named `{name}`")));
        }
        FaceRefForm::Point(p) => p,
    };
    let holds = |b: &solidcraft_doc::ModelBody| -> Result<bool> {
        Ok(!b.body.is_mesh() && near_bounds(b, point) && b.body.face_at_point(point).map_err(|e| bad(cmd, e.to_string()))?.is_some())
    };
    if let Some(name) = body {
        let b = st.body(name).ok_or_else(|| bad(cmd, super::no_body(name, st.bodies.iter().map(|b| b.name.as_str()))))?;
        // A mesh body has no faces: name it and the way out, not the picked point (#33734).
        if b.body.is_mesh() {
            return Err(bad(cmd, mesh_has_no_faces(name)));
        }
        return holds(b)?.then_some(b).ok_or_else(|| bad(cmd, format!("the picked point is not on a face of `{name}`")));
    }
    let mut owner: Option<&solidcraft_doc::ModelBody> = None;
    for b in &st.bodies {
        if holds(b)? {
            if let Some(other) = owner {
                return Err(bad(cmd, format!("the face pick is ambiguous between `{}` and `{}`; give `body`", other.name, b.name)));
            }
            owner = Some(b);
        }
    }
    owner.ok_or_else(|| {
        let why = solidcraft_doc::construct::mesh_pick_refusal(st, point);
        bad(cmd, why.as_deref().unwrap_or("the picked point is not on a body face"))
    })
}

/// The refusal of a command that needs a face, for the mesh body `name`, with the way out.
fn mesh_has_no_faces(name: &str) -> String {
    format!("`{name}` is a mesh body, which has no faces; use Convert Mesh to make it a solid first")
}

/// Why a picked face of `b` has no plane to work on.
fn not_planar_faces(b: &solidcraft_doc::ModelBody) -> String {
    if b.body.is_mesh() { mesh_has_no_faces(&b.name) } else { "faces must be planar".into() }
}

/// The body a command that works on one body's faces applies to: `body` when given, or else the
/// one body every picked point lies on, so the feature keeps it (its evaluation otherwise takes
/// the body whose box is nearest the first point, and coincident faces tie there).
/// A point on coincident faces of several bodies (bodies touching flush) says none of them:
/// evaluation decides as it always has, and the command's result warns and names them
/// ([`FacesBody::warn`]). With one body, names among the picks or picks on no face, nothing is
/// chosen here and evaluation decides as before.
/// Which bodies a point lies on is decided by each body's exact boundary
/// ([`bodies_on_boundary`]), never by its display mesh: two bodies that touch along a line (gears
/// in mesh) both hold a point on that line, whichever tessellation comes out nearer.
pub(super) fn faces_body(s: &Session, p: &Value, refs: &[Value], points: &[Vec3]) -> FacesBody {
    if let Some(n) = str_(p, "body") {
        return FacesBody { body: Some(n.to_string()), tie: None, hidden: None };
    }
    let none = FacesBody { body: None, tie: None, hidden: None };
    let st = s.model.state();
    if st.bodies.len() < 2 || refs.iter().any(Value::is_string) {
        return none;
    }
    let mut found: Option<String> = None;
    for (k, &pt) in points.iter().enumerate() {
        let mut on = bodies_on_boundary_nth(&st, pt, seen_before(points, k));
        let name = match on.len() {
            0 => return none,
            1 => on.remove(0),
            // Evaluation still decides, as it always has; the result says the pick was shared.
            _ => return FacesBody { body: None, tie: Some((pt, on)), hidden: None },
        };
        match &found {
            Some(f) if *f != name => {
                // Where no body has a face at every pick, the evaluation refuses by itself.
                let on: Vec<_> = points.iter().map(|&p| bodies_holding(&st, p)).collect();
                let one = st.bodies.iter().any(|b| on.iter().all(|held| held.contains(&b.name)));
                return FacesBody { hidden: one.then(|| [f.clone(), name]), ..none };
            }
            Some(_) => {}
            None => found = Some(name),
        }
    }
    FacesBody { body: found, tie: None, hidden: None }
}

/// How many of `points` before the one at `k` are the same point: picks on parts placed apart can
/// be one point in their own frames, and are told apart by their order.
fn seen_before(points: &[Vec3], k: usize) -> usize {
    points.get(k).map_or(0, |p| points.iter().take(k).filter(|q| *q == p).count())
}

/// Keeps the saved name of a face pick whose point an edit sends as it was saved, where that name is
/// still the face there on another body than the one the point alone finds: the picks of two parts
/// built at one place are one point, and the saved names tell them apart.
pub(super) fn keep_names_sent_again(st: &solidcraft_doc::ModelState, saved: &solidcraft_doc::Feature, now: &mut solidcraft_doc::Feature) {
    if now.kind.face_point_fields() != ["faces"] || now.kind.face_body().is_some() || saved.kind.face_point_fields() != ["faces"] {
        return;
    }
    let (points, before) = (now.kind.face_points(), saved.kind.face_points());
    let on = |name: &str, pt: Vec3| solidcraft_doc::naming::locate_face_on_body(st, None, name, pt).filter(|hit| hit.on_point).map(|hit| hit.body);
    for (k, (&pt, name)) in points.iter().zip(&mut now.face_names).enumerate() {
        let same = before.iter().zip(&saved.face_names).filter(|(p, _)| **p == pt).nth(seen_before(&points, k));
        let Some((_, old)) = same.filter(|(_, old)| !old.is_empty() && *old != name) else { continue };
        if on(old, pt).is_some_and(|body| on(name, pt) != Some(body)) {
            name.clone_from(old);
        }
    }
}

/// Gives each face pick of a feature on several bodies the name of the face it has on the body it
/// was picked on. `names` are those found by the points alone, on the first body with a face there:
/// two parts built at one place in their own components, and placed apart, both have one there.
/// Picks on one body keep `names`. `given` is the command's own list of faces: a face it gives by
/// name is on the body with that name, and is no pick.
pub(super) fn name_on_picked_bodies(
    st: &solidcraft_doc::ModelState,
    kind: &solidcraft_doc::FeatureKind,
    given: Option<&Value>,
    names: &mut [String],
) {
    let points = kind.face_points();
    if kind.face_point_fields() != ["faces"] || kind.face_body().is_some() || names.len() != points.len() {
        return;
    }
    let given = given.and_then(Value::as_array).filter(|refs| refs.len() == points.len());
    let mut picks: Vec<Vec3> = Vec::new();
    let mut bodies: Vec<Option<String>> = Vec::new();
    for (k, &pt) in points.iter().enumerate() {
        if let Some(name) = given.and_then(|refs| refs.get(k)).and_then(Value::as_str) {
            let hit = solidcraft_doc::naming::locate_one(st, None, name).ok();
            bodies.push(hit.and_then(|hit| st.bodies.get(hit.body)).map(|b| b.name.clone()));
            continue;
        }
        picks.push(pt);
        let on = crate::frames::picked_nth(pt, seen_before(&picks, picks.len() - 1)).map(|on| model_names(st, &on));
        bodies.push(on.and_then(|on| if let [body] = on.as_slice() { Some(body.clone()) } else { None }));
    }
    let mut picked = bodies.iter().flatten();
    let first = picked.next();
    if picked.all(|b| Some(b) == first) {
        return;
    }
    for ((&pt, body), name) in points.iter().zip(&bodies).zip(names) {
        let Some(b) = body.as_deref().and_then(|b| st.body(b)) else { continue };
        if let Some(own) = b.body.face_at_point(pt).ok().flatten().and_then(|face| b.picked_face_name(face, pt)) {
            *name = own;
        }
    }
}

/// The bodies whose exact boundary holds `p`, in model order. A pick of the running command
/// that was resolved against the placed model names its bodies, as for [`face_at_in`] (#419).
/// A body's exact box, grown by a micrometre, skips bodies away from the point before the
/// kernel's exact classification decides.
pub(super) fn bodies_on_boundary(st: &solidcraft_doc::ModelState, p: Vec3) -> Vec<String> {
    if let Some(names) = crate::frames::picked(p).filter(|n| !n.is_empty()) {
        return model_names(st, &names);
    }
    bodies_holding(st, p)
}

/// [`bodies_on_boundary`] for the running command's `nth` pick seen at `p` (counting from 0): two
/// picks on parts placed apart can be one point in their own frames, and the first pick's bodies
/// are not the second's.
pub(super) fn bodies_on_boundary_nth(st: &solidcraft_doc::ModelState, p: Vec3, nth: usize) -> Vec<String> {
    match crate::frames::picked_nth(p, nth).filter(|n| !n.is_empty()) {
        Some(names) => model_names(st, &names),
        None => bodies_holding(st, p),
    }
}

/// The bodies whose exact boundary holds `p`, in model order.
fn bodies_holding(st: &solidcraft_doc::ModelState, p: Vec3) -> Vec<String> {
    st.bodies
        .iter()
        .filter(|b| near_bounds(b, p))
        .filter(|b| matches!(b.body.classify_point(p), Ok(solidcraft_kernel::PointClass::OnBoundary)))
        .map(|b| b.name.clone())
        .collect()
}

fn near_bounds(b: &solidcraft_doc::ModelBody, p: Vec3) -> bool {
    let Ok(bounds) = b.body.exact_bounds() else { return true };
    let (lo, hi, grow) = (bounds.min, bounds.max, 1e-3);
    p.x >= lo.x - grow && p.x <= hi.x + grow && p.y >= lo.y - grow && p.y <= hi.y + grow && p.z >= lo.z - grow && p.z <= hi.z + grow
}

/// What [`faces_body`] found for a command's face picks.
pub(super) struct FacesBody {
    /// The body to save in the feature: the one named, or the one every pick lies on.
    pub body: Option<String>,
    /// A pick on coincident faces of several bodies (bodies touching flush), and those bodies.
    tie: Option<(Vec3, Vec<String>)>,
    /// The first pick's body and another picked one, where one body has a face at every pick, each
    /// in its own frame: parts built at one place and placed apart. A feature that works on one body
    /// and looks its faces up by their points alone takes all the picks for that body's.
    hidden: Option<[String; 2]>,
}

impl FacesBody {
    /// The refusal of a feature on one body whose picks lie on two that their points do not tell
    /// apart ([`Self::hidden`]): it would change the first and say nothing of the other. In the
    /// words Shell's own evaluation has for picks it can tell apart (#29460).
    pub(super) fn refuse_hidden(&self, kind: &solidcraft_doc::FeatureKind) -> Result<()> {
        let (cmd, one) = match kind {
            solidcraft_doc::FeatureKind::Shell { .. } => ("solid.shell", "shell one body at a time"),
            solidcraft_doc::FeatureKind::OffsetFace { .. } => ("solid.offset_face", "offset the faces of one body at a time"),
            solidcraft_doc::FeatureKind::Draft { .. } => ("solid.draft", "draft the faces of one body at a time"),
            solidcraft_doc::FeatureKind::DeleteFace { .. } => ("face.delete", "delete the faces of one body at a time"),
            solidcraft_doc::FeatureKind::ReplaceFace { .. } => ("solid.replace_face", "replace the faces of one body at a time"),
            _ => return Ok(()),
        };
        match &self.hidden {
            Some([a, b]) => Err(bad(cmd, format!("the picked faces are on more than one body ({a} and {b}): {one}"))),
            None => Ok(()),
        }
    }

    /// The body a face of the picks is looked up on: the feature's, or for a shared pick the
    /// first body it lies on, as the faces are the same there.
    pub fn lookup(&self) -> Option<&str> {
        self.body.as_deref().or_else(|| self.tie.as_ref().and_then(|(_, b)| b.first()).map(String::as_str))
    }

    /// The command's result, with a warning when a pick lay on coincident faces of several
    /// bodies: it names them and the body that changed, so a caller can name one with `body`.
    pub fn warn(&self, mut out: Value) -> Value {
        let Some((pt, tied)) = &self.tie else { return out };
        let at = [pt.x, pt.y, pt.z].map(short_number).join(", ");
        let changed = out.get("changed_bodies").and_then(Value::as_array).and_then(|a| a.first()).and_then(Value::as_str).map(str::to_string);
        let mut note = format!("the face at [{at}] is on {}", and_list(tied));
        if let Some(c) = changed {
            note.push_str(&format!(", and {c} was changed"));
        }
        note.push_str("; name one with `body` to choose");
        let note = match out.get("warning").and_then(Value::as_str) {
            Some(w) if !w.is_empty() => format!("{w}; {note}"),
            _ => note,
        };
        if let Some(o) = out.as_object_mut() {
            o.insert("warning".into(), json!(note));
        }
        out
    }

    /// `err`, the refusal of a feature on the picks, said for a pick on coincident faces of
    /// several bodies. Two bodies that hold a face under one name (the halves of a split both
    /// keep the cut face) leave the pick unable to say which to use, and the feature then lost
    /// "the reference ... as it was picked"; it names the bodies and `body` instead. Only when
    /// the reference that was lost is the tied pick's own face: another pick's lost reference
    /// keeps its message, as the tied bodies are not what failed.
    pub fn explain(&self, s: &Session, err: crate::EngineError) -> crate::EngineError {
        let Some((pt, tied)) = &self.tie else { return err };
        let text = err.to_string();
        let Some((_, lost)) = solidcraft_doc::reselect_parts(&text) else { return err };
        let st = s.model.state();
        let holds = |name: &str| lost == name || lost.strip_prefix(name).is_some_and(|rest| rest.starts_with('#') || rest.starts_with('['));
        let tied_face_lost =
            tied.iter().any(|b| st.body(b).and_then(|b| solidcraft_doc::naming::face_name_at_body(b, *pt)).is_some_and(|name| holds(&name)));
        if !tied_face_lost {
            return err;
        }
        let at = [pt.x, pt.y, pt.z].map(short_number).join(", ");
        crate::EngineError::Other(format!(
            "the face at [{at}] is on {} at once and they hold a face of the same name there (the halves of a split, for one), so the pick cannot say which to use: name one with `body`",
            and_list(tied)
        ))
    }
}

/// What an extrude says of its `key` point on faces of the bodies `held`, one of which, `taken`,
/// it went by.
pub(super) fn shared_point_note(key: &str, point: Vec3, held: &[String], taken: &str) -> String {
    let at = [point.x, point.y, point.z].map(short_number).join(", ");
    format!(
        "the `{key}` point [{at}] is on {}, and the extrude took the face of {taken}; to choose, pick a point that only one of them holds",
        and_list(held)
    )
}

/// A coordinate for a message: at most three decimals, without trailing zeros.
fn short_number(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".to_string() } else { s.to_string() }
}

/// "A", "A and B", "A, B and C".
fn and_list(names: &[String]) -> String {
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        Some((last, _)) => last.clone(),
        None => String::new(),
    }
}

/// A face reference as given, before it is looked up: see [`face_ref`].
pub(crate) enum FaceRefForm<'a> {
    Point(Vec3),
    Name(&'a str),
}

/// What [`face_ref`] reads `v` as, without the design: a point, or a name of 1…512 bytes.
pub(crate) fn face_ref_form(v: &Value) -> std::result::Result<FaceRefForm<'_>, &'static str> {
    if let Some(name) = v.as_str() {
        if name.is_empty() || name.len() > 512 {
            return Err("a face name is 1…512 characters");
        }
        return Ok(FaceRefForm::Name(name));
    }
    vec3(v).or_else(|| v.get("point").and_then(vec3)).map(FaceRefForm::Point).ok_or("a face is a point [x, y, z] on it, or its name from model.faces")
}

/// The face a point picks: its body, its index, how far the point is from it, and the body's
/// size, which says how near a pick must be to hold it ([`FaceHit::near`]).
pub(super) struct FaceHit {
    pub body: String,
    pub face: u32,
    pub distance: f64,
    size: f64,
}

impl FaceHit {
    /// How far from a face a point may lie and still be on it: a thousandth of the body's size
    /// (at least 1 µm).
    pub(super) fn tolerance(&self) -> f64 {
        (self.size * 1e-3).max(1e-3)
    }

    /// Is the point near enough to hold the face: within [`FaceHit::tolerance`] ten times over,
    /// as picks placed on faces are taken.
    pub(super) fn near(&self) -> bool {
        self.distance <= self.tolerance() * 10.0
    }
}

/// The face under a point of `only` (any body when `None`). Where faces of several bodies are
/// equally near (bodies touching flush), the pick is ambiguous: `Err` names those bodies.
/// A pick of the running command was resolved against the placed model, so the body under it
/// wins: a body that only shares its place in the model is not in the way (#419). A named
/// body still wins over that.
fn face_at_in(s: &Session, p: Vec3, only: Option<&str>) -> std::result::Result<Option<FaceHit>, Vec<String>> {
    let st = s.model.state();
    match (crate::frames::picked(p), only) {
        (Some(names), None) if names.len() > 1 => Err(model_names(&st, &names)),
        (Some(names), None) => {
            let under = names.first().and_then(|n| st.bodies.iter().find(|b| b.definition_name() == n.as_str()).map(|b| b.name.clone()));
            face_at_state(&st, p, under.as_deref())
        }
        (_, only) => face_at_state(&st, p, only),
    }
}

/// The body under the running command's `nth` pick seen at `p` (counting from 0), by the name the
/// model gives it: two picks on parts placed apart can be one point in their own frames, and
/// [`face_at_in`] alone finds the first one's body for both. `None` when the command did not
/// pick it on a placed model, or bodies meet there (the face lookup then says so).
pub(super) fn body_under_pick(s: &Session, p: Vec3, nth: usize) -> Option<String> {
    let names = crate::frames::picked_nth(p, nth)?;
    let [name] = names.as_slice() else { return None };
    s.model.state().bodies.iter().find(|b| b.definition_name() == name.as_str()).map(|b| b.name.clone())
}

/// The names the model gives the bodies a pick met.
fn model_names(st: &solidcraft_doc::ModelState, names: &[String]) -> Vec<String> {
    names.iter().map(|n| st.bodies.iter().find(|b| b.definition_name() == n.as_str()).map(|b| b.name.clone()).unwrap_or_else(|| n.clone())).collect()
}

/// The face of `only` (any body when `None`) nearest `p`, however far ([`FaceHit::near`] says
/// whether it holds the point). A B-rep body's face is found by the exact distance to its trimmed
/// faces, never by its display mesh; a mesh body has no exact faces, so its nearest facet answers.
/// Where faces of several bodies are equally near (bodies touching flush), the pick is ambiguous:
/// `Err` names those bodies, in model order.
pub(super) fn face_at_state(st: &solidcraft_doc::ModelState, p: Vec3, only: Option<&str>) -> std::result::Result<Option<FaceHit>, Vec<String>> {
    if !p.is_finite() {
        return Ok(None);
    }
    let mut best: Option<FaceHit> = None;
    let mut tied: Vec<String> = Vec::new();
    for b in st.bodies.iter().filter(|b| only.is_none_or(|n| b.name == n)) {
        let bounds = b.body.exact_bounds().ok();
        // A body out of reach of the best face so far, ties included, holds no face as near: its
        // faces are not measured.
        if let (Some(x), Some(bounds)) = (&best, &bounds)
            && super::features::out_of_pick_reach(bounds, p, x.distance + 1e-8)
        {
            continue;
        }
        #[cfg(test)]
        tests::count_body_scan();
        let near = if b.body.is_mesh() {
            super::mesh::nearest_facet(b, p)
        } else {
            b.body.nearest_face(p).and_then(|(d, f)| Some((u32::try_from(f).ok()?, d)))
        };
        let Some((face, d)) = near else { continue };
        if best.as_ref().is_none_or(|x| d < x.distance - 1e-8) {
            let size = bounds.map(|x| x.diagonal()).filter(|d| d.is_finite() && *d > 0.0).unwrap_or_else(|| b.body.size());
            best = Some(FaceHit { body: b.name.clone(), face, distance: d, size });
            tied.clear();
        } else if best.as_ref().is_some_and(|x| (d - x.distance).abs() <= 1e-8) {
            tied.push(b.name.clone());
        }
    }
    match best {
        Some(b) if !tied.is_empty() => Err(std::iter::once(b.body).chain(tied).collect()),
        b => Ok(b),
    }
}

/// Circle through three points.
fn circumcircle(a: Vec2, b: Vec2, c: Vec2) -> Option<(Vec2, f64)> {
    let d = 2.0 * (a.x * (b.y - c.y) + b.x * (c.y - a.y) + c.x * (a.y - b.y));
    if d.abs() < 1e-12 {
        return None;
    }
    let (a2, b2, c2) = (a.len2(), b.len2(), c.len2());
    let o = Vec2::new((a2 * (b.y - c.y) + b2 * (c.y - a.y) + c2 * (a.y - b.y)) / d, (a2 * (c.x - b.x) + b2 * (a.x - c.x) + c2 * (b.x - a.x)) / d);
    let r = o.dist(a);
    (o.is_finite() && r.is_finite() && r < 1e8).then_some((o, r))
}

fn xy(v: Vec2) -> Value {
    json!([v.x, v.y])
}

/// The picked points split into runs of coplanar, equally oriented faces of one body, in the
/// order each run is first picked. Every pick is resolved against the body as it is now.
pub(super) fn face_groups(s: &Session, points: &[Vec3], cmd: &str, face_body: Option<&str>) -> Result<Vec<Vec<Vec3>>> {
    if points.len() > 1024 {
        return Err(bad(cmd, "faces exceed the 1024-face limit"));
    }
    let state = s.model.state();
    let mut groups: Vec<(String, cad_values::Plane, Vec<Vec3>)> = Vec::new();
    for &point in points {
        if !point.is_finite() {
            return Err(bad(cmd, "faces must be finite points"));
        }
        let hit = face_at_in(s, point, face_body)
            .map_err(|_| bad(cmd, "ambiguous face; specify face_body"))?
            .ok_or_else(|| bad(cmd, "no body face at a selected point"))?;
        let body = state.body(&hit.body).ok_or_else(|| bad(cmd, "selected body disappeared"))?;
        let plane = body.body.planar_face(hit.face as usize).ok_or_else(|| bad(cmd, not_planar_faces(body)))?;
        if !hit.near() {
            return Err(bad(cmd, "no body face at a selected point"));
        }
        let name = hit.body;
        let tolerance = (body.body.size() * 1e-9).max(1e-8);
        match groups
            .iter_mut()
            .find(|(n, base, _)| *n == name && base.normal().dot(plane.normal()) >= 1.0 - 1e-9 && base.height(plane.origin).abs() <= tolerance)
        {
            Some((_, _, run)) => run.push(point),
            None => groups.push((name, plane, vec![point])),
        }
    }
    Ok(groups.into_iter().map(|(_, _, run)| run).collect())
}

/// Coplanar faces share one linked profile sketch and one Extrude feature. Resolve every
/// pick before editing the document, so later picks never search an already modified body.
pub(super) fn sketch_of_faces(s: &mut Session, points: &[Vec3], cmd: &str, face_body: Option<&str>, fixed: bool) -> Result<(u64, Vec<Vec2>, String)> {
    let first = points.first().copied().ok_or_else(|| bad(cmd, "faces must not be empty"))?;
    if points.len() > 1024 {
        return Err(bad(cmd, "faces exceed the 1024-face limit"));
    }
    let state = s.model.state();
    // Each face: its index, a point inside it and where it was picked.
    let mut picked: Vec<(usize, Vec3, Vec3)> = Vec::new();
    let mut common: Option<(String, cad_values::Plane)> = None;
    for &point in points {
        if !point.is_finite() {
            return Err(bad(cmd, "faces must be finite points"));
        }
        let hit = face_at_in(s, point, face_body)
            .map_err(|_| bad(cmd, "ambiguous face; specify face_body"))?
            .ok_or_else(|| bad(cmd, "no body face at a selected point"))?;
        let body = state.body(&hit.body).ok_or_else(|| bad(cmd, "selected body disappeared"))?;
        let plane = body.body.planar_face(hit.face as usize).ok_or_else(|| bad(cmd, not_planar_faces(body)))?;
        let tolerance = (body.body.size() * 1e-9).max(1e-8);
        if !hit.near() {
            return Err(bad(cmd, "no body face at a selected point"));
        }
        let (index, name) = (hit.face, hit.body);
        if let Some((previous, base)) = &common {
            if *previous != name || base.normal().dot(plane.normal()) < 1.0 - 1e-9 || base.height(plane.origin).abs() > tolerance {
                return Err(bad(cmd, "faces must be coplanar, equally oriented faces of one body"));
            }
        } else {
            common = Some((name.clone(), plane));
        }
        if picked.iter().any(|(face, ..)| *face == index as usize) {
            continue;
        }
        let inside = point_inside(body, index).unwrap_or(point);
        picked.push((index as usize, inside, point));
    }
    let (id, first_inside, _) = sketch_of_face(s, first, cmd, face_body, fixed)?;
    let (body, _) = common.ok_or_else(|| bad(cmd, "no faces selected"))?;
    let doc = s.placed_document();
    let source = state.body(&body).ok_or_else(|| bad(cmd, "source body disappeared"))?;
    let component = doc.model_body_component(source);
    let path = if component == s.active_component {
        s.active_occurrence_path.clone().unwrap_or_else(|| doc.first_path(component))
    } else {
        let placements = super::component::properties::placements(&doc, cmd)?;
        if placements.iter().filter(|(owner, _, _)| *owner == component).count() != 1 {
            return Err(bad(cmd, "activate the selected occurrence before extruding its faces"));
        }
        doc.first_path(component)
    };
    let placement = EmbossFace::component_frame(&doc, component, &path)?;
    let placement = doc.model_body_offset(source).map(|offset| mat_mul(&placement, offset)).unwrap_or(placement);
    let author_path = s.active_occurrence_path.clone().unwrap_or_else(|| doc.first_path(s.active_component));
    let author = EmbossFace::component_frame(&doc, s.active_component, &author_path)?;
    let inverse = mat_inverse(&author).ok_or_else(|| bad(cmd, "invalid face profile author frame"))?;
    let into_author = mat_mul(&inverse, &placement);
    drop(doc);
    let others: Vec<_> = picked.iter().skip(1).map(|(index, _, point)| (*index, *point)).collect();
    super::sketch_project::project_internal_faces(s, id, &body, &others)?;
    s.refresh();
    let plane = s.model.state().sketch(id).map(|sketch| sketch.plane).ok_or_else(|| bad(cmd, "face profile sketch disappeared"))?;
    let mut selected = vec![first_inside];
    selected.extend(picked.iter().skip(1).map(|(_, point, _)| plane.to_local(apply_point(&into_author, *point))));
    Ok((id, selected, body))
}

/// A point inside face `face` of `b`, off its boundary, from the kernel
/// ([`solidcraft_kernel::Body::point_inside_face`]): a B-rep face's internal point, or a mesh
/// body's facet's, the centroid of its largest triangle.
fn point_inside(b: &solidcraft_doc::ModelBody, face: u32) -> Option<Vec3> {
    b.body.point_inside_face(face as usize).ok().filter(|p| p.is_finite())
}

/// Most edges a face used as a profile may have (#18061): an extrusion takes at most 16,384 curves
/// (`solidcore_ops::sweep::MAX_CURVES`), and an edge that runs over a seam gives two. A sketch's own
/// limit, 20,000 points, lies above.
const MAX_PROFILE_EDGES: usize = 16_000;

/// Whether a face with `edges` edges (seams left out) can be a profile. A face with too many is
/// refused with its count and the limit, so the user knows what is wrong (#18061).
fn profile_edge_count(cmd: &str, edges: usize) -> Result<()> {
    if edges == 0 {
        return Err(bad(cmd, "the face has no usable boundary"));
    }
    if edges > MAX_PROFILE_EDGES {
        return Err(bad(cmd, format!("the face has {edges} edges; a face used as a profile can have at most {MAX_PROFILE_EDGES}")));
    }
    Ok(())
}

/// The refusal `e` of a face's own sketch: one that the outline's points, an arc's centre among them,
/// do not fit in says that it is the face. It stays [`EngineError::Other`](crate::EngineError), which
/// the engine tries once more where the body was saved by another build.
fn outline_refused(cmd: &str, edges: usize, e: crate::EngineError) -> crate::EngineError {
    let full = solidcraft_sketch::SketchError::TooLarge.to_string();
    // (the number in the message follows the preferences, so only its start is compared)
    if e.to_string().split(" (").next() == full.split(" (").next() {
        crate::EngineError::Other(format!("{cmd}: the outline of the face, with {edges} edges, does not fit: {full}"))
    } else {
        e
    }
}

/// Start a sketch on the planar face at `point` holding a copy of the face boundary. Returns
/// the sketch id, a point inside the face (sketch coordinates), and the picked body's name.
/// The sketch is left active. `fixed` puts it on the face's plane as a fixed plane, which
/// doesn't follow later changes to the face: for a face whose history can't keep an
/// attachment (a converted mesh's, #6612), as the refusal of the attached sketch says.
pub(super) fn sketch_of_face(s: &mut Session, point: Vec3, cmd: &str, face_body: Option<&str>, fixed: bool) -> Result<(u64, Vec2, String)> {
    let none = || match face_body {
        Some(b) => bad(cmd, format!("no face of `{b}` at `face`")),
        None => bad(cmd, "no body face at `face`"),
    };
    let hit = face_at_in(s, point, face_body)
        .map_err(|names| bad(cmd, format!("faces of several bodies meet at `face` ({}): name one with `face_body`", names.join(", "))))?
        .ok_or_else(none)?;
    if !hit.near() {
        return Err(none());
    }
    let tol = hit.tolerance();
    let (f, body) = (hit.face, hit.body);
    let (planar, inside, edges, mesh) = {
        let st = s.model.state();
        let picked = st.body(&body).ok_or_else(none)?;
        if picked.body.is_mesh() {
            // A mesh body has no exact faces: its facet is planar when its triangles all face one way.
            let normals = super::mesh::facet_normals(picked, f);
            let n0 = *normals.first().ok_or_else(|| bad(cmd, "degenerate face"))?;
            (normals.iter().all(|n| n.dot(n0) >= 1.0 - 1e-6), point_inside(picked, f), super::mesh::facet_edges(picked, f), true)
        } else {
            // A B-rep face is planar when the kernel finds its exact surface flat, as New Sketch's
            // picker takes it; its outline is its edges' exact curves.
            let flat = matches!(picked.body.sketch_plane_of_face(f as usize), SketchPlane::Flat(_));
            (flat, point_inside(picked, f), picked.body.face_edge_polylines(f as usize), false)
        }
    };
    if !planar {
        // An imported mesh is as a rule one facet as a whole, so a box of it reads as curved, and
        // Offset Face refuses a mesh body too.
        if mesh {
            return Err(bad(cmd, mesh_has_no_faces(&body)));
        }
        // Offset Face is the way to move a curved face, so an extrude says so.
        let hint = if cmd == "solid.extrude" { "; to move a curved face, use Offset Face" } else { "" };
        let what = match cmd {
            "solid.loft" => "be loft sections",
            "solid.revolve" => "be revolved",
            "solid.sweep" => "be swept",
            _ => "be extruded",
        };
        return Err(bad(cmd, format!("only planar faces can {what}{hint}")));
    }
    // A point well inside the face, or the pick where none can be found.
    let inside = inside.unwrap_or(point);
    profile_edge_count(cmd, edges.len())?;
    let run = |s: &mut Session, id: &str, p: Value| -> Result<Value> {
        let spec = crate::find_command(id).ok_or_else(|| bad(cmd, id))?;
        (spec.run)(s, &p)
    };
    // Command frame normalization already made `point` definition-local. Capture takes
    // world coordinates; convert exactly once using the picked body's actual occurrence.
    let state = s.model.state();
    let doc = s.placed_document();
    let picked = state.body(&body).ok_or_else(|| bad(cmd, "picked body disappeared"))?;
    let component = doc.model_body_component(picked);
    let path = if component == s.active_component {
        s.active_occurrence_path.clone().unwrap_or_else(|| doc.first_path(component))
    } else {
        // The command mapper discarded the original placement when making this pick
        // definition-local. A repeated cross-owner source cannot be re-found safely.
        let placements = super::component::properties::placements(&doc, cmd)?;
        if placements.iter().filter(|(owner, _, _)| *owner == component).count() != 1 {
            return Err(bad(cmd, "activate the picked occurrence before generating a face profile from a repeated component"));
        }
        doc.first_path(component)
    };
    let placement = EmbossFace::component_frame(&doc, component, &path)?;
    let placement = doc.model_body_offset(picked).map(|offset| mat_mul(&placement, offset)).unwrap_or(placement);
    let world_inside = apply_point(&placement, inside);
    let world_body = doc.world_body_name(&state, &body, component, &path);
    let author_path = s.active_occurrence_path.clone().unwrap_or_else(|| doc.first_path(s.active_component));
    let author = EmbossFace::component_frame(&doc, s.active_component, &author_path)?;
    let author_inverse = mat_inverse(&author).ok_or_else(|| bad(cmd, "invalid face profile author frame"))?;
    let author_inside = apply_point(&author_inverse, world_inside);
    drop(doc);
    // The face's boundary is the profile: it stays profile geometry, even when the design
    // projects references as construction. As construction it would leave the sketch with no
    // profile at all, and the feature that uses the face would have nothing to build.
    let construction = s.project_construction;
    s.project_construction = false;
    let r = super::sketch::create_face_profile(
        s,
        &json!({"plane": {"face": [world_inside.x, world_inside.y, world_inside.z], "body": world_body, "index": f, "path":path, "fixed": fixed}, "project_edges": true}),
        &body,
        f as usize,
        point,
    );
    s.project_construction = construction;
    let r = r.map_err(|e| outline_refused(cmd, edges.len(), e))?;
    let sid = r.get("sketch").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "could not start a sketch on the face"))?;
    s.refresh();
    let plane = s.model.state().sketch(sid).map(|ss| ss.plane).ok_or_else(|| bad(cmd, "could not start a sketch on the face"))?;
    // The face's edges came in as linked projections: they follow the face when earlier
    // features change, so nothing is copied.
    if r.get("projected").is_some_and(|x| !x.is_null()) {
        return Ok((sid, plane.to_local(author_inside), body));
    }
    for e in &edges {
        let pts: Vec<Vec2> = e.iter().map(|p| plane.to_local(*p)).collect();
        let (Some(first), Some(last)) = (pts.first().copied(), pts.last().copied()) else { continue };
        let closed = pts.len() > 3 && first.dist(last) < tol;
        let circle = if pts.len() >= 4 {
            let n = pts.len() - usize::from(closed);
            let (a, b, c) = (pts.first(), pts.get(n / 3), pts.get(2 * n / 3));
            match (a, b, c) {
                (Some(a), Some(b), Some(c)) => circumcircle(*a, *b, *c).filter(|(o, r)| pts.iter().all(|q| (q.dist(*o) - r).abs() < tol)),
                _ => None,
            }
        } else {
            None
        };
        match circle {
            Some((o, r)) if closed => run(s, "sketch.circle.center", json!({"center": xy(o), "radius": r}))?,
            Some(_) => {
                let mid = pts.get(pts.len() / 2).copied().unwrap_or(first);
                run(s, "sketch.arc.three_point", json!({"start": xy(first), "end": xy(last), "through": xy(mid)}))?
            }
            None => {
                let mut list: Vec<Value> = Vec::new();
                for q in &pts {
                    // Drop points that repeat (a closed polyline ends where it starts).
                    if list.last().is_none_or(|l| l != &xy(*q)) {
                        list.push(xy(*q));
                    }
                }
                let closed_poly = list.len() > 2 && list.first() == list.last();
                if closed_poly {
                    list.pop();
                }
                run(s, "sketch.line", json!({"points": list, "closed": closed_poly}))?
            }
        };
    }
    Ok((sid, plane.to_local(author_inside), body))
}

#[cfg(test)]
#[path = "face_tests.rs"]
mod tests;
