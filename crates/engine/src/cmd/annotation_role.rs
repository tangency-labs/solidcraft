//! What faces are for (#36625): `annotation.role.set`, `.clear` and `.list`. The records are
//! [`solidcraft_doc::face_roles`]'. A function is the person's word: it is never read off a shape,
//! and setting one changes no annotation. `annotation.suggest` (`cmd/annotation_suggest.rs`)
//! proposes datums, fits and tolerances from it.

use serde_json::Value;
use solidcraft_doc::Document;
use solidcraft_doc::annotations::is_size_dimension;
use solidcraft_doc::drawing::dimension::{ContactFace, ContactSurface, EdgePick};
use solidcraft_doc::face_roles::{self, FaceRole, FitChoice, MAX_FACES, MadeOn, Role, RoleFace};

use super::CommandSpec;
use super::annotation::json;
use super::drawing_dimension::status_words;
use crate::params::bad;
use crate::schema::annotation_suggest::{
    ContactWord, FitParam, MadeResult, RoleClearParams, RoleClearResult, RoleFaceResult, RoleListParams, RoleListResult, RoleResult, RoleSet,
    RoleSetParams, RoleSetResult,
};
use crate::schema::drawing_dimension::FaceParam;
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const SET: &str = "annotation.role.set";
const CLEAR: &str = "annotation.role.clear";
const LIST: &str = "annotation.role.list";

const SET_CONTRACT: TypedContract<RoleSetParams> = TypedContract::new();
const CLEAR_CONTRACT: TypedContract<RoleClearParams> = TypedContract::new();
const LIST_CONTRACT: TypedContract<RoleListParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(SET, "Set Function of Faces", crate::checked!("annotation.role.set", set))
        .icon("edit").contract(&SET_CONTRACT).output(output_schema_for::<RoleSetResult>)
        .params("role?: id of the function to change (without it a new one); set: {component? (default 0; a new one only), faces?: [faces], function?: support|centring|locating_pin|sliding_guide|press_fit|stop|seal|thread|bearing_seat|keyway|retaining_groove|free, with_compatible?: take the other pieces of a split plane or cylinder too, mates_with?: a face of another part, load?: rotating|stationary|unknown, fit?: {fit (\"\" takes it away), source?: chosen|required|supplier, why?}, budget_mm? (0 takes it away)}; dry_run? → the function, and compatible: other faces of the body that belong to them, such as the other half of a cut bore, that aren't part of it. Other faces keep the rest, the chosen fit too. Changes no annotation. One undo step if changed."),
    CommandSpec::new(CLEAR, "Clear Function of Faces", crate::checked!("annotation.role.clear", clear))
        .icon("delete").doc_only().contract(&CLEAR_CONTRACT).output(output_schema_for::<RoleClearResult>)
        .params("role: id → removed, and kept: the annotations accepted from its suggestions, which stay. One undo step."),
    CommandSpec::new(LIST, "List Functions of Faces", crate::checked!("annotation.role.list", list))
        .icon("list").noundo().read_only().contract(&LIST_CONTRACT).output(output_schema_for::<RoleListResult>)
        .params("component?: id (default all) → roles: [{role, component, function, faces, status (ok|lost), why?, shape (flat|bore|shaft|other), mates_with?, load, fit?, budget_mm?, compatible, made: the annotations accepted from it that are still there}]. Read-only."),
];

/// A face as a reply says it.
fn face_result(f: &RoleFace) -> RoleFaceResult {
    RoleFaceResult { body: f.face.body.clone(), name: f.face.name.clone(), path: f.face.path.clone(), at: f.at.into() }
}

/// What the faces of a function are together, on the model as it is now.
pub(super) struct Contact {
    /// Its faces, one each in the function's order.
    pub faces: Vec<ContactFace>,
    pub surface: ContactSurface,
    /// The exact area of all its faces; `None` where the kernel gives one none.
    pub area: Option<f64>,
    /// Other faces on the same cylinder that aren't part of it.
    pub compatible: Vec<RoleFace>,
}

impl Contact {
    pub fn word(&self) -> ContactWord {
        match self.surface {
            ContactSurface::Flat { .. } => ContactWord::Flat,
            ContactSurface::Round { internal: true, .. } => ContactWord::Bore,
            ContactSurface::Round { internal: false, .. } => ContactWord::Shaft,
            ContactSurface::Other => ContactWord::Other,
        }
    }
}

/// The faces of `role` on the model: they are one flat level, or on one cylinder.
///
/// # Errors
/// Why a face isn't found, or why the faces don't go together.
pub(super) fn contact(s: &Session, role: &FaceRole) -> std::result::Result<Contact, String> {
    let mut found = Vec::new();
    for f in &role.faces {
        found.push(s.doc.contact_face(&s.model, &f.face).map_err(|status| {
            let (word, why, _) = status_words(status);
            why.unwrap_or_else(|| format!("face `{}` is {word}", f.face.name))
        })?);
    }
    let area = found.iter().map(|c| c.area).try_fold(0.0, |sum, a| a.map(|a| sum + a));
    let Some(first) = found.first() else { return Err("it has no face".into()) };
    for (other, f) in found.iter().zip(&role.faces).skip(1) {
        let fits = match (first.surface, other.surface) {
            (ContactSurface::Flat { point, normal }, ContactSurface::Flat { point: p, normal: n }) => {
                cad_geom::held_moves::one_level((point.into(), normal.into()), (p.into(), n.into()), LEVEL)
            }
            (ContactSurface::Round { .. }, ContactSurface::Round { .. }) => first.body == other.body && first.on.contains(&other.index),
            _ => false,
        };
        if !fits {
            return Err(format!("face `{}` isn't on the same plane or cylinder as the first one: give it a function of its own", f.face.name));
        }
    }
    let mut compatible = Vec::new();
    if let Some(one) = role.faces.first() {
        for index in first.beside.iter().copied().take(MAX_FACES) {
            let Ok((face, at)) = s.doc.face_with_point(&s.model, &first.body, index, &one.face.path) else { continue };
            if !role.faces.iter().any(|f| f.face == face) {
                compatible.push(RoleFace { face, at });
            }
        }
    }
    let surface = first.surface;
    Ok(Contact { faces: found, surface, area, compatible })
}

/// How far two flat faces may lie from one level, in mm, and still be one support.
const LEVEL: f64 = 1e-6;

/// The face `pick` names, as a function saves it.
fn read_face(s: &Session, placed: &Document, pick: &FaceParam, cmd: &str) -> Result<RoleFace> {
    let refused = |e: solidcraft_doc::DocError| bad(cmd, e.to_string());
    let face = placed.face_reference(&s.model, &pick.pick, &pick.path).map_err(refused)?;
    let at = match &pick.pick {
        EdgePick::Point(at) => *at,
        EdgePick::Index { body, index } => placed.face_with_point(&s.model, body, *index, &pick.path).map_err(refused)?.1,
    };
    Ok(RoleFace { face, at })
}

/// `base`, or a new function `id`, with what `set` says, and its faces on the model. Nothing is
/// saved.
///
/// # Errors
/// What is missing or doesn't go together.
pub(super) fn with(s: &Session, base: Option<&FaceRole>, id: u64, set: &RoleSet, cmd: &str) -> Result<(FaceRole, Contact)> {
    let mut role = match base {
        Some(base) => {
            if set.component.is_some_and(|c| c != base.component) {
                return Err(bad(cmd, "a function stays in its component: make a new one in the other"));
            }
            base.clone()
        }
        None => {
            let function = set.function.ok_or_else(|| bad(cmd, "say what the faces are for: `function`"))?;
            let component = set.component.unwrap_or(0);
            if component != 0 && !s.doc.components.iter().any(|c| c.id == component) {
                return Err(bad(cmd, format!("no component {component}")));
            }
            let role = Role::from(function);
            FaceRole { id, component, faces: Vec::new(), role, mates_with: None, load: None, fit: None, budget_mm: None, made: Vec::new() }
        }
    };
    if let Some(function) = set.function {
        role.role = function.into();
    }
    let placed = s.placed_document();
    if let Some(faces) = &set.faces {
        role.faces.clear();
        for pick in faces {
            let face = read_face(s, &placed, pick, cmd)?;
            if !role.faces.iter().any(|f| f.face == face.face) {
                role.faces.push(face);
            }
        }
    }
    if let Some(mate) = &set.mates_with {
        role.mates_with = Some(read_face(s, &placed, mate, cmd)?);
    }
    if let Some(load) = set.load {
        role.load = load.load();
    }
    if let Some(fit) = &set.fit {
        let choice = FitChoice { fit: fit.fit.trim().to_owned(), source: fit.source.into(), why: fit.why.trim().to_owned() };
        role.fit = Some(choice).filter(|c| !c.fit.is_empty());
    }
    if let Some(budget) = set.budget_mm {
        role.budget_mm = Some(budget).filter(|b| *b != 0.0);
    }
    role.validate().map_err(|e| bad(cmd, e.to_string()))?;
    let owner = |f: &RoleFace| s.doc.body_component(&f.face.body, f.face.origin_feature);
    if let Some(f) = role.faces.iter().find(|f| owner(f) != role.component) {
        return Err(bad(cmd, format!("face `{}` belongs to component {}, not {}", f.face.name, owner(f), role.component)));
    }
    let mut found = contact(s, &role).map_err(|why| bad(cmd, why))?;
    if set.with_compatible && !found.compatible.is_empty() {
        role.faces.append(&mut found.compatible);
        role.validate().map_err(|e| bad(cmd, e.to_string()))?;
        found = contact(s, &role).map_err(|why| bad(cmd, why))?;
    }
    Ok((role, found))
}

/// The annotations accepted from `role` that the design still has.
pub(super) fn made(doc: &Document, role: &FaceRole) -> Vec<MadeResult> {
    let found = |m: &face_roles::Made| {
        let (kind, id, plane) = match &m.on {
            MadeOn::Datum(id) => ("datum", Value::from(*id), doc.annotations.datum(*id)?.0.id),
            MadeOn::Frame(id) => ("frame", Value::from(*id), doc.annotations.frame(*id)?.0.id),
            MadeOn::Dimension { plane, constraint } => {
                is_size_dimension(&doc.annotations.plane(*plane)?.sketch, constraint).then_some(())?;
                ("dimension", Value::from(constraint.clone()), *plane)
            }
        };
        Some(MadeResult { suggestion: m.suggestion.clone(), kind: kind.into(), id, plane: Some(plane), source: m.source.map(Into::into) })
    };
    role.made.iter().filter_map(found).collect()
}

fn result(s: &Session, role: &FaceRole) -> RoleResult {
    let found = contact(s, role);
    let (status, why) = match &found {
        Ok(_) => ("ok", None),
        Err(why) => ("lost", Some(why.clone())),
    };
    let found = found.ok();
    RoleResult {
        role: role.id,
        component: role.component,
        function: role.role.into(),
        faces: role.faces.iter().map(face_result).collect(),
        status: status.into(),
        why,
        shape: found.as_ref().map(Contact::word),
        mates_with: role.mates_with.as_ref().map(face_result),
        load: role.load.into(),
        fit: role.fit.as_ref().map(fit_result),
        budget_mm: role.budget_mm,
        compatible: found.iter().flat_map(|c| &c.compatible).map(face_result).collect(),
        made: made(&s.doc, role),
    }
}

pub(super) fn fit_result(fit: &FitChoice) -> FitParam {
    FitParam { fit: fit.fit.clone(), source: fit.source.into(), why: fit.why.clone() }
}

pub(super) fn faces_result(faces: &[RoleFace]) -> Vec<RoleFaceResult> {
    faces.iter().map(face_result).collect()
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let request: RoleSetParams = crate::schema::read(SET, p)?;
    let base = match request.role {
        Some(id) => Some(s.doc.face_roles.iter().find(|r| r.id == id).cloned().ok_or_else(|| bad(SET, format!("no function {id}")))?),
        None => None,
    };
    if base.is_none() && request.set.faces.as_ref().is_none_or(Vec::is_empty) {
        return Err(bad(SET, "pick the faces: `faces`"));
    }
    let id = match &base {
        Some(base) => base.id,
        None => s.doc.next_item_id()?,
    };
    let (role, _) = with(s, base.as_ref(), id, &request.set, SET)?;
    let changed = base.as_ref() != Some(&role);
    let reply = RoleSetResult { role: result(s, &role), changed, dry_run: request.dry_run };
    let mut probe = s.doc.face_roles.clone();
    keep(&mut probe, role);
    face_roles::validate(&probe).map_err(|e| bad(SET, e.to_string()))?;
    if changed && !request.dry_run {
        if base.is_none() {
            s.doc_mut().allocate_id()?;
        }
        s.doc_mut().face_roles = probe;
    }
    json(reply)
}

/// `role` in `roles`, in place of the one with its id.
pub(super) fn keep(roles: &mut Vec<FaceRole>, role: FaceRole) {
    match roles.iter_mut().find(|r| r.id == role.id) {
        Some(old) => *old = role,
        None => roles.push(role),
    }
}

fn clear(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<RoleClearParams>(CLEAR, p)?.role;
    let role = s.doc.face_roles.iter().find(|r| r.id == id).ok_or_else(|| bad(CLEAR, format!("no function {id}")))?;
    let kept = made(&s.doc, role);
    s.doc_mut().face_roles.retain(|r| r.id != id);
    json(RoleClearResult { role: id, kept })
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let request: RoleListParams = crate::schema::read(LIST, p)?;
    let wanted = s.doc.face_roles.iter().filter(|r| request.component.is_none_or(|c| c == r.component));
    json(RoleListResult { roles: wanted.map(|r| result(s, r)).collect() })
}
