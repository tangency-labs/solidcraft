//! Dogbone: the inside corner edges (or the faces whose inside corners) to relieve, the router
//! bit's diameter and where each relief sits. The command finds the inside corners and says
//! which edges it skipped.
use crate::dialogs::tool_body::ToolBody;
use crate::{
    SolveApp,
    dialogs::{Kind, shown_expr},
    selection::{EDGES, PLANAR_FACES, SelInput, point_value},
    tool_form::Field,
};
use cad_values::Vec3;
use serde_json::{Map, Value, json};
use solidcraft_engine::{
    Sel,
    doc::{
        Feature, FeatureKind, apply_point, apply_vector,
        dogbone::{DogboneSide, DogboneStyle},
        expr::Kind as ValueKind,
    },
};

/// Keys of the dialog's `extra` for the stored picks Edit Feature could not bring back (`[x,y,z]`
/// points) and the body they stand on; they go to the command with the picked ones.
const KEPT_EDGES: &str = "kept_edges";
/// The body the kept `along` was shown on (never sent to the command).
const SHOWN_ON: &str = "shown_on";
const KEPT_FACES: &str = "kept_faces";
const KEPT_BODY: &str = "kept_body";

/// The styles in the dialog's order.
const STYLES: [DogboneStyle; 3] = [DogboneStyle::Normal, DogboneStyle::Minimal, DogboneStyle::TBone];

#[derive(Clone, Debug)]
pub struct Dogbone {
    /// The bit's diameter.
    pub diameter: String,
    /// An index into [`STYLES`].
    pub style: usize,
    /// Minimal: how far short of the corner the relief stops; empty: the command's default.
    pub gap: String,
    /// T-bone: 0 the longer wall, 1 the shorter.
    pub side: usize,
    /// The largest corner angle relieved.
    pub max_angle: String,
}

impl Default for Dogbone {
    fn default() -> Self {
        // A 1/8" bit, the smallest common router bit for plywood and MDF.
        Self { diameter: "3.175 mm".into(), style: 0, gap: String::new(), side: 0, max_angle: "90 deg".into() }
    }
}

pub fn start(_: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == "solid.dogbone").then(|| (Kind::Dogbone(Dogbone::default()), vec![SelInput::new("ui.dogbone.corners", EDGES | PLANAR_FACES, true)]))
}

pub fn rows(app: &SolveApp, host: &mut impl ToolBody, c: &mut Dogbone, extra: &mut Map<String, Value>) -> bool {
    // The stored picks Edit Feature could not bring back go to the command with the picked ones,
    // so the dialog says how many there are, and drops them on request: a kept point the command
    // refuses would otherwise fail every Apply of this feature.
    let kept = kept_picks(extra);
    if kept > 0 {
        let mut drop_kept = false;
        host.show([
            Field::hint("dogbone_kept", &tr!(app, "ui.dogbone.kept", count = &kept.to_string())),
            Field::action("dogbone_drop_kept", tr!(app, "ui.dogbone.drop_kept"), true, &mut drop_kept),
        ]);
        if drop_kept {
            for key in [KEPT_EDGES, KEPT_FACES, KEPT_BODY] {
                extra.remove(key);
            }
        }
    }
    let mut enter = host.show([
        Field::expr("dogbone_diameter", tr!(app, "ui.dogbone.diameter"), &mut c.diameter, ""),
        Field::choice(
            "dogbone_style",
            tr!(app, "ui.dogbone.style"),
            &mut c.style,
            &[tr!(app, "ui.dogbone.normal"), tr!(app, "ui.dogbone.minimal"), tr!(app, "ui.dogbone.t_bone")],
        ),
    ]);
    let sides = [tr!(app, "ui.dogbone.longer"), tr!(app, "ui.dogbone.shorter")];
    let style_field = match STYLES.get(c.style) {
        Some(DogboneStyle::Minimal) => Some(Field::expr("dogbone_gap", tr!(app, "ui.dogbone.gap"), &mut c.gap, "")),
        Some(DogboneStyle::TBone) => Some(Field::choice("dogbone_side", tr!(app, "ui.dogbone.side"), &mut c.side, &sides)),
        _ => None,
    };
    enter |= host.show(style_field.into_iter().chain([Field::expr("dogbone_max_angle", tr!(app, "ui.dogbone.max_angle"), &mut c.max_angle, "")]));
    enter
}

/// How many stored picks (edges and faces) the dialog's `extra` keeps for the command.
fn kept_picks(extra: &Map<String, Value>) -> usize {
    [KEPT_EDGES, KEPT_FACES].iter().filter_map(|key| extra.get(*key).and_then(Value::as_array)).map(Vec::len).sum()
}

pub fn commands(app: &SolveApp, c: &Dogbone, inputs: &[SelInput], extra: &Map<String, Value>) -> Result<Vec<(String, Value)>, String> {
    let picks = crate::selection::items(inputs, 0);
    let mut edges = Vec::new();
    let mut faces = Vec::new();
    let mut bodies: Vec<&str> = Vec::new();
    for s in picks {
        match s {
            Sel::Edge { body, point, .. } => {
                edges.push(json!([point.x, point.y, point.z]));
                bodies.push(body);
            }
            Sel::Face { body, point, .. } => {
                faces.push(json!([point.x, point.y, point.z]));
                bodies.push(body);
            }
            _ => {}
        }
    }
    // Picks Edit Feature could not bring back, as stored, on the body the feature named (none:
    // any body, so no body is named for the command).
    let kept_body = extra.get(KEPT_BODY).and_then(Value::as_str);
    let mut any_body = false;
    for (key, list) in [(KEPT_EDGES, &mut edges), (KEPT_FACES, &mut faces)] {
        let kept = extra.get(key).and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        list.extend(kept.iter().cloned());
        if !kept.is_empty() {
            match kept_body {
                Some(b) => bodies.push(b),
                None => any_body = true,
            }
        }
    }
    if edges.is_empty() && faces.is_empty() {
        return Err(tr!(app, "error.dogbone_corners").into());
    }
    let style = STYLES.get(c.style).copied().unwrap_or_default();
    let mut args = json!({"diameter": c.diameter});
    if let Value::Object(args) = &mut args {
        // An angle not typed stands for the command's default (90 deg).
        if !c.max_angle.trim().is_empty() {
            args.insert("max_angle".into(), json!(c.max_angle));
        }
        if !edges.is_empty() {
            args.insert("edges".into(), Value::Array(edges));
        }
        if !faces.is_empty() {
            args.insert("faces".into(), Value::Array(faces));
        }
        // Picks on one body name it, so a flush face of another body is never taken (#4555).
        if !any_body
            && let Some(first) = bodies.first()
            && bodies.iter().all(|b| b == first)
        {
            args.insert("body".into(), json!(first));
        }
        if style != DogboneStyle::Normal {
            args.insert("style".into(), json!(style.id()));
        }
        if style == DogboneStyle::Minimal && !c.gap.trim().is_empty() {
            args.insert("gap".into(), json!(c.gap));
        }
        if style == DogboneStyle::TBone {
            args.insert("side".into(), json!(if c.side == 1 { DogboneSide::Shorter } else { DogboneSide::Longer }.id()));
        }
        // The bit's axis as it was shown on one body says nothing about a body turned otherwise: there
        // the command works it out from the picks.
        let turned = match (extra.get(SHOWN_ON).and_then(Value::as_str), bodies.first()) {
            (Some(on), Some(body)) => !crate::dialogs_surface::placed_alike(&app.session, on, body),
            _ => false,
        };
        let own = [KEPT_EDGES, KEPT_FACES, KEPT_BODY, SHOWN_ON];
        for (k, v) in extra.iter().filter(|(k, _)| !own.contains(&k.as_str()) && !(turned && *k == "along")) {
            args.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    Ok(vec![("solid.dogbone".into(), args)])
}

pub fn for_feature(app: &SolveApp, f: &Feature) -> Option<(Kind, Vec<SelInput>, Map<String, Value>)> {
    let FeatureKind::Dogbone { edges, faces, diameter, style, gap, side, max_angle, along, body } = &f.kind else { return None };
    let (_, mut inputs) = start(app, "solid.dogbone")?;
    let c = Dogbone {
        diameter: shown_expr(diameter, ValueKind::Length),
        style: STYLES.iter().position(|s| s == style).unwrap_or(0),
        gap: gap.as_ref().map(|e| shown_expr(e, ValueKind::Length)).unwrap_or_default(),
        side: usize::from(*side == DogboneSide::Shorter),
        max_angle: max_angle.as_ref().map_or_else(|| "90 deg".into(), |e| shown_expr(e, ValueKind::Angle)),
    };
    // Each pick comes back by its stored name first, as Fillet's and Shell's do, so a pocket
    // that moved keeps its corners; a pick with no name comes back where it was stored, on the
    // body the feature names.
    // A pick that comes back neither way (its face or edge is not in the model as it stands) is
    // kept as stored and handed to the command again, so Apply never drops its relief without a
    // word: the command relieves it, or refuses the point it cannot find.
    let s = &app.session;
    let only = body.as_deref();
    let mut items = Vec::new();
    let mut kept_edges = Vec::new();
    let mut kept_faces = Vec::new();
    for (i, e) in edges.iter().enumerate() {
        match f
            .edge_names
            .get(i)
            .and_then(|name| crate::dialogs::named_refill(s, only, name, e.0, true))
            .or_else(|| crate::dialogs::edge_sel_on(s, only, e.0))
        {
            Some(pick) => items.push(pick),
            None => kept_edges.push(e.0),
        }
    }
    for (i, p) in faces.iter().enumerate() {
        match f
            .face_names
            .get(i)
            .and_then(|name| crate::dialogs::named_refill(s, only, name, p.0, false))
            .or_else(|| crate::dialogs::face_sel_on(s, only, p.0))
        {
            Some(pick) => items.push(pick),
            None => kept_faces.push(p.0),
        }
    }
    // What is kept as stored is in the frame of the body, and the command takes it where the design
    // shows the body picked (#46137).
    let on = match items.first() {
        Some(Sel::Edge { body, .. } | Sel::Face { body, .. }) => Some(body.clone()),
        _ => only.map(str::to_string),
    };
    let own = crate::dialogs::feature_frame(s, f.component);
    let frame = on.as_ref().map_or(own, |body| crate::dialogs_surface::shown_frame(s, body, &own));
    let shown_points = |points: Vec<Vec3>| Value::Array(points.into_iter().map(|p| point_value(apply_point(&frame, p))).collect());
    if let Some(input) = inputs.first_mut() {
        input.items = items;
    }
    // Kept as it is: the dialog has no field for the bit's axis.
    let mut extra = Map::new();
    if let Some(a) = along {
        extra.insert("along".into(), point_value(apply_vector(&frame, a.0)));
        if let Some(on) = on {
            extra.insert(SHOWN_ON.into(), json!(on));
        }
    }
    if !kept_edges.is_empty() || !kept_faces.is_empty() {
        extra.insert(KEPT_EDGES.into(), shown_points(kept_edges));
        extra.insert(KEPT_FACES.into(), shown_points(kept_faces));
        if let Some(b) = only {
            extra.insert(KEPT_BODY.into(), json!(b));
        }
    }
    Some((Kind::Dogbone(c), inputs, extra))
}
