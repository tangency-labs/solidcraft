//! Draft Angle Curve (`sketch.draft_curve`): the curves along which picked faces have a draft angle
//! to a pull direction, the border Draft Analysis colours, added to the active sketch as linked 3D
//! curves (as Isoparametric Curve and Intersection Curve add theirs). The curves are the kernel's
//! (`solidcraft_kernel::draft_curves`), reached through the link's resolution in the document
//! (`solidcraft_doc::project::draft_curve`).

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_geom::Vec3Geom as _;
use solidcraft_kernel::FaceDraft;
use solidcraft_sketch::{LinkKind, LinkSource};

use super::sketch_project::{one_link, relink};
use super::{CommandSpec, axis_dir_form, in_sketch};
use crate::params::{bad, num, str_, vec3};
use crate::schema::sketch_draft_curve::{DraftCurveParams, DraftCurveResult, FaceWithout};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

/// Two points (in mm, by their size where they are far out) or unit directions this close are one:
/// rounding, far below what a pick or a typed value tells apart.
const SAME: f64 = 1e-9;

const DRAFT_CURVE_CONTRACT: TypedContract<DraftCurveParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] =
    &[CommandSpec::new("sketch.draft_curve", "Draft Angle Curve", crate::checked!("sketch.draft_curve", draft_curve))
        .at("SKETCH", "REFERENCE")
        .icon("draft_curve")
        .enabled(in_sketch)
        .contract(&DRAFT_CURVE_CONTRACT)
        .output(output_schema_for::<DraftCurveResult>)
        .params(concat!(
            "faces: [[x,y,z]…] (a point on each face, all of one body), body? (default: the body nearest the first point); ",
            "pull?: [x,y,z]|X|Y|Z the pull direction (default Z); angle?: degrees, more than -90 and less than 90 (default 0): ",
            "0 is a wall along the pull, more a face that looks along it, less one that hangs over, as Draft Analysis measures it; ",
            "link?: id (a draft angle curve's link in the active sketch: change it to these values, keeping its ids). ",
            "The curves go on over the edges between the faces; lines and circles are exact, others cubic splines fitted to 0.00001 mm, measured at five places of each piece. ",
            "Needs an active sketch: linked 3D curves that follow the body. The reply lists the faces that have the angle everywhere ",
            "(a flat wall, a cone), those that never reach it and places where a curve may be missing; when no face gives a curve the ",
            "command is refused, saying so, and the sketch stays as it was",
            created_doc!()
        ))];

/// Points and a pull direction that are those of `old` but for rounding are the ones it has: an edit
/// gives them in the world, and into a moved or turned part's frame and back they come a last digit
/// off. So what is not changed keeps its value, however often it is edited.
fn keep_stored(old: &LinkSource, new: &mut LinkSource) {
    let (LinkSource::DraftCurve { faces: was, pull: along, .. }, LinkSource::DraftCurve { faces, pull, .. }) = (old, new) else { return };
    let same = |a: Vec3, b: Vec3| (a - b).len() <= SAME * a.len().max(1.0);
    for at in faces.iter_mut() {
        if let Some(stored) = was.iter().find(|p| same(**p, *at)) {
            *at = *stored;
        }
    }
    if same(*along, *pull) {
        *pull = *along;
    }
}

fn draft_curve(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.draft_curve";
    let faces: Vec<Vec3> = (p.get("faces").and_then(Value::as_array).filter(|f| !f.is_empty()))
        .and_then(|faces| faces.iter().map(vec3).collect())
        .ok_or_else(|| bad(cmd, "`faces` must list a point [x,y,z] on each face"))?;
    if faces.len() > crate::schema::sketch_draft_curve::MAX_FACES {
        return Err(bad(cmd, "too many faces"));
    }
    let body = str_(p, "body").unwrap_or("").to_string();
    let pull = match p.get("pull") {
        None | Some(Value::Null) => Vec3::Z,
        Some(v) => axis_dir_form(v).map_err(|_| bad(cmd, "`pull` must be X, Y, Z or a non-zero direction [x, y, z]"))?,
    };
    let angle = match p.get("angle") {
        None | Some(Value::Null) => 0.0,
        Some(_) => num(p, "angle").filter(|a| a.abs() < 90.0).ok_or_else(|| bad(cmd, "`angle` must be more than -90 and less than 90 degrees"))?,
    };
    let link = match p.get("link") {
        None | Some(Value::Null) => None,
        Some(v) => {
            Some(v.as_str().filter(|l| !l.is_empty()).ok_or_else(|| bad(cmd, "`link` must be the id of a draft angle curve's link"))?.to_string())
        }
    };
    let picked = faces.clone();
    let src = LinkSource::DraftCurve { body, faces, pull, angle };
    // What each face has, in the order given, with its name: the names are worked out only here, not
    // each time the link is read again.
    type Report = (Vec<(FaceDraft, String)>, Vec<Vec3>);
    let report = |st: &solidcraft_doc::ModelState, src: &LinkSource| -> solidcraft_doc::Result<Report> {
        let found = solidcraft_doc::project::draft_curve(st, src)?;
        let names = found.source.bodies().first().and_then(|b| st.body(b)).map(solidcraft_doc::naming::face_names).unwrap_or_default();
        let faces = found.faces.iter().map(|(has, i)| (*has, names.get(*i).cloned().unwrap_or_default())).collect();
        Ok((faces, found.unclear))
    };
    let (made, (faces, unclear)) = match link {
        None => {
            // The curves as the link will resolve them, and the refusal word for word, from the
            // model the link reads: the one before the active sketch, in the sketch's frame.
            let r = match super::sketch_store::active(s) {
                Some(id) => {
                    let before = s.model.state_before(id);
                    let doc = super::sketch_project::placed_candidate(s, &s.doc);
                    let named: Vec<&str> = src.bodies().into_iter().filter(|b| !b.is_empty()).collect();
                    let st = super::sketch_project::state_for_sketch(s, &doc, id, &before, &named).map_err(|e| bad(cmd, e.to_string()))?;
                    report(&st, &src)
                }
                None => report(&s.model.state(), &src),
            }
            .map_err(|e| bad(cmd, e.to_string()))?;
            (one_link(s, cmd, LinkKind::Include, src)?, r)
        }
        Some(link) => relink(
            s,
            cmd,
            &link,
            src,
            |old| matches!(old, LinkSource::DraftCurve { .. }),
            |st, old, src| {
                keep_stored(old, src);
                report(st, src)
            },
        )?,
    };
    let with = |state: FaceDraft| {
        let faces = picked.iter().zip(&faces).filter(|(_, (has, _))| *has == state);
        faces.map(|(p, (_, name))| FaceWithout { at: [p.x, p.y, p.z], name: name.clone() }).collect()
    };
    serde_json::to_value(DraftCurveResult {
        made,
        everywhere: with(FaceDraft::Everywhere),
        nowhere: with(FaceDraft::Nowhere),
        unclear: unclear.iter().map(|p| [p.x, p.y, p.z]).collect(),
        created: None,
        param_warnings: Vec::new(),
    })
    .map_err(|e| bad(cmd, e.to_string()))
}
