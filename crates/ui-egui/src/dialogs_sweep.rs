//! The options Sweep and Surface Sweep share (#771): how the profile turns along the path, a
//! twist over the path's length, the profile's scale at the end, and guide rails with how they
//! reshape the profile. Loft and Surface Loft take the same guide rails (#201).

use crate::dialogs::ModeDrafts;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::selection::SelectionExt as _;
use crate::tool_form::Field;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::doc::{Expr, Mat, PathEntry, RailFit, SweepOrientation, SweepRail};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::kernel::MAX_LOFT_RAILS;
use solidcraft_engine::{Sel, Session};

use crate::SolveApp;
use crate::selection::{CURVES, EDGES, FACES, SelInput};

/// The orientation choices, in combo order: perpendicular, parallel, a direction, faces.
const ORIENTATIONS: [&str; 4] = ["Turn with Path", "Keep as Drawn", "Follow Direction", "Square to Faces"];
/// The orientation choice that takes a picked direction.
const DIRECTION: usize = 2;
/// The orientation choice that takes the faces the path lies on.
pub const SQUARE_TO_FACES: usize = 3;
/// The pick input Square to Faces adds, under the Orientation row.
pub const PATH_FACES: &str = "Faces";
/// An Angle to Faces field that leaves the profile as drawn.
const AS_DRAWN: &str = "0 deg";
/// A twist field that means no twist.
const NO_TWIST: &str = "0 deg";
/// An end scale field that means no scaling.
const NO_SCALE: &str = "1";
/// The rail fits, in combo order: scale, stretch.
const RAIL_FITS: [&str; 2] = ["Scale", "Stretch"];

/// A sweep dialog's options.
#[derive(Clone, Debug, PartialEq)]
pub struct SweepOpts {
    /// An index into [`ORIENTATIONS`].
    pub orientation: usize,
    pub twist: String,
    pub scale: String,
    /// A stored direction (world), used while no direction is picked.
    pub direction: Option<Vec3>,
    /// The angle the profile is turned by at the path's start, for Square to Faces.
    pub angle_to_faces: String,
    /// An index into [`RAIL_FITS`].
    pub rail_fit: usize,
}

impl Default for SweepOpts {
    fn default() -> Self {
        SweepOpts { orientation: 0, twist: NO_TWIST.into(), scale: NO_SCALE.into(), direction: None, angle_to_faces: AS_DRAWN.into(), rail_fit: 0 }
    }
}

impl SweepOpts {
    /// A feature's stored options as dialog values; `frame` maps the feature's component frame to
    /// the world (a stored direction is in the component's frame). A direction along an origin
    /// axis comes back as a pick of that axis.
    pub fn of(
        orientation: &SweepOrientation,
        twist: &Option<Expr>,
        scale: &Option<Expr>,
        rail_fit: RailFit,
        frame: &Mat,
    ) -> (SweepOpts, Option<Sel>) {
        let mut o = SweepOpts {
            twist: twist.as_ref().map_or_else(|| NO_TWIST.into(), |t| t.to_string()),
            scale: scale.as_ref().map_or_else(|| NO_SCALE.into(), |k| k.to_string()),
            rail_fit: rail_fit_index(rail_fit),
            ..SweepOpts::default()
        };
        let mut pick = None;
        match orientation {
            SweepOrientation::Perpendicular => {}
            SweepOrientation::Parallel => o.orientation = 1,
            SweepOrientation::Direction(d) => {
                o.orientation = DIRECTION;
                let world = solidcraft_engine::doc::apply_vector(frame, d.0);
                match world.normalized().and_then(world_axis) {
                    Some(name) => pick = Some(Sel::Axis { name: name.into(), feature: None }),
                    None => o.direction = Some(world),
                }
            }
            SweepOrientation::Faces(on) => {
                o.orientation = SQUARE_TO_FACES;
                if let Some(angle) = &on.angle {
                    o.angle_to_faces = angle.to_string();
                }
            }
        }
        (o, pick)
    }
}

/// The input that picks the faces a Square to Faces sweep's path lies on.
pub fn faces_input() -> SelInput {
    SelInput::new(PATH_FACES, FACES, true).chains().tip("ui.sweep_faces_tip").follows_control()
}

/// The picks of the faces a stored sweep is square to, `frame` as [`SweepOpts::of`] takes it and
/// `names` the feature's saved face names: each face as the sweep finds it, by its name, where an
/// earlier feature may have moved it off the saved point; by the point where it has no name.
pub fn face_sels(s: &Session, orientation: &SweepOrientation, frame: &Mat, names: &[String]) -> Vec<Sel> {
    let Some(on) = orientation.faces() else { return Vec::new() };
    let world = |p: Vec3| solidcraft_engine::doc::apply_point(frame, p);
    on.faces
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let named = names.get(i).and_then(|name| crate::dialogs::moved_face_refill(s, &on.body.0, name, world(p.0)));
            named.or_else(|| crate::dialogs::face_sel_shown_on(s, &on.body.0, world(p.0)))
        })
        .collect()
}

/// The faces picked for Square to Faces, among a sweep dialog's `inputs`.
pub fn picked_faces(inputs: &[SelInput]) -> &[Sel] {
    inputs.iter().find(|i| i.label == PATH_FACES).map_or(&[], |i| i.items.as_slice())
}

/// The origin axis a direction runs along (its way), if any.
fn world_axis(d: Vec3) -> Option<&'static str> {
    [("X", Vec3::X), ("Y", Vec3::Y), ("Z", Vec3::Z)].into_iter().find(|(_, a)| d.cross(*a).len() < 1e-9 && d.dot(*a) > 0.0).map(|(n, _)| n)
}

/// The input that picks a Follow Direction sweep's direction: an axis, a sketch line or a
/// straight edge.
pub fn direction_input() -> SelInput {
    SelInput::direction("Direction")
}

/// The guide rail rows' labels, in order: a loft takes up to [`MAX_LOFT_RAILS`] rails.
const RAIL_LABELS: &[&str] = &[
    "Rail",
    "Second Rail",
    "Rail 3",
    "Rail 4",
    "Rail 5",
    "Rail 6",
    "Rail 7",
    "Rail 8",
    "Rail 9",
    "Rail 10",
    "Rail 11",
    "Rail 12",
    "Rail 13",
    "Rail 14",
    "Rail 15",
    "Rail 16",
];

/// What a sweep's rail rows say on hover, as a message id. A sweep's rails run beside its path.
pub const SWEEP_RAIL_TIP: &str = "ui.sweep_rail_tip";
/// What a Loft's rail rows say on hover, as a message id: they pick its centerline too.
pub const LOFT_RAIL_TIP: &str = "ui.loft_rail_tip";
/// What a Surface Loft's rail rows say on hover, as a message id: with rails or a centerline it
/// takes fewer kinds of section and end than a Loft.
pub const SURFACE_LOFT_RAIL_TIP: &str = "ui.surface_loft_rail_tip";

/// The input that picks rail `k`'s curves or edges of a body (from 0), in order along the rail; optional. `tip` is
/// what its row says on hover (a message id).
fn rail_input(k: usize, tip: Option<&'static str>) -> SelInput {
    let mut input = SelInput::new(RAIL_LABELS.get(k).copied().unwrap_or("Rail"), CURVES | EDGES, true);
    input.tip = tip;
    input
}

/// The inputs that pick a sweep's or a loft's first two guide rails: the first rail's curves and
/// the second's, in order along each rail; both optional. `tip` is what the rows say on hover, and
/// the rows a loft adds after them say the same ([`grow_rails`]).
pub fn rail_inputs(tip: &'static str) -> [SelInput; 2] {
    [rail_input(0, Some(tip)), rail_input(1, Some(tip))]
}

/// Adds the next rail row to a loft's (the inputs from `first` on), with the first row's hover text.
fn push_rail(inputs: &mut Vec<SelInput>, first: usize) {
    let tip = inputs.get(first).and_then(|rail| rail.tip);
    inputs.push(rail_input(inputs.len().saturating_sub(first), tip));
}

/// Keeps a loft's rail rows (the inputs from `first` on) as one list that grows as rails are picked
/// (#12185): two rows at least, one more once the last row has a pick, up to [`MAX_LOFT_RAILS`]
/// rows, and at most one empty row at the end beyond the first two.
pub fn grow_rails(inputs: &mut Vec<SelInput>, first: usize) {
    while inputs.len() < first + 2 {
        push_rail(inputs, first);
    }
    while inputs.len() > first + 2 && inputs[inputs.len() - 1].items.is_empty() && inputs[inputs.len() - 2].items.is_empty() {
        inputs.pop();
    }
    if inputs.last().is_some_and(|input| !input.items.is_empty()) && inputs.len() - first < MAX_LOFT_RAILS {
        push_rail(inputs, first);
    }
}

/// Sets the rail rows from `first` on to the stored rails' picks, adding a row for each rail past
/// the rows there are (#12185); [`grow_rails`] then settles the empty rows.
pub fn fill_rails(inputs: &mut Vec<SelInput>, first: usize, rails: impl IntoIterator<Item = Vec<Sel>>) {
    for (k, items) in rails.into_iter().enumerate() {
        if inputs.len() <= first + k {
            push_rail(inputs, first);
        }
        inputs[first + k].items = items;
    }
}

/// [`grow_rails`] for a Loft or Surface Loft dialog, keeping its active row and its open list on
/// rows that still exist (#12185). Other dialogs are left alone.
pub fn grow_loft_rails(d: &mut crate::dialogs::Dialog) {
    if !matches!(d.kind, crate::dialogs::Kind::Loft { .. } | crate::dialogs::Kind::Surface(crate::dialogs_surface::Surf::Loft { .. })) {
        return;
    }
    // Target Bodies stays after the rails.
    crate::dialogs::targets::without_input(d, |d| {
        grow_rails(&mut d.inputs, 1);
        d.active = d.active.min(d.inputs.len().saturating_sub(1));
    });
    if d.listed.is_some_and(|i| i >= d.inputs.len()) {
        d.listed = None;
    }
}

/// The path picked as a chain of a body's edges: the body and a point on each edge (#2216).
/// `None` when the path is the curves of a sketch, which is the other way a path is picked.
/// A refused mix names the pick that doesn't fit (#39616).
pub fn edge_path(s: &Session, picks: &[Sel]) -> Result<Option<(String, Vec<Value>)>, String> {
    body_edges(picks, |edges| mixed_path(s, picks, edges), two_bodies)
}

/// The profile picked as edges of a body, as [`edge_path`] reads a path (#14313).
pub fn edge_profile(picks: &[Sel]) -> Result<Option<(String, Vec<Value>)>, String> {
    let mixed = |_| "the profile is either profiles and curves of a sketch or the edges of a body".to_string();
    body_edges(picks, mixed, |_| "the profile's edges must be of one body".to_string())
}

/// The body the picked edges are on and a point on each: `mixed` (given the number of edges) when
/// other picks are among them, `apart` when they are on several bodies. `None` when no edge is picked.
fn body_edges(
    picks: &[Sel],
    mixed: impl FnOnce(usize) -> String,
    apart: impl FnOnce(&[&Sel]) -> String,
) -> Result<Option<(String, Vec<Value>)>, String> {
    let edges: Vec<&Sel> = picks.iter().filter(|x| matches!(x, Sel::Edge { .. })).collect();
    if edges.is_empty() {
        return Ok(None);
    }
    if edges.len() != picks.len() {
        return Err(mixed(edges.len()));
    }
    let Some(Sel::Edge { body, .. }) = edges.first().copied() else { return Ok(None) };
    if edges.iter().any(|x| !matches!(x, Sel::Edge { body: b, .. } if b == body)) {
        return Err(apart(&edges));
    }
    let points =
        edges.iter().filter_map(|x| if let Sel::Edge { point, .. } = x { Some(crate::selection::point_value(*point)) } else { None }).collect();
    Ok(Some((body.clone(), points)))
}

/// Why a path of both body edges and other picks is refused. The odd pick is the one of the
/// fewer kind; with as many of each, the one that is not an edge, such as a sketch line that a
/// click took instead of the edge under it (#39616).
fn mixed_path(s: &Session, picks: &[Sel], edges: usize) -> String {
    const EITHER: &str = "the path is either the curves of a sketch or the edges of a body";
    let odd_is_edge = edges < picks.len().saturating_sub(edges);
    let Some(odd) = picks.iter().find(|x| matches!(x, Sel::Edge { .. }) == odd_is_edge) else { return EITHER.into() };
    let (name, is) = match odd {
        Sel::Edge { body, index, .. } => (format!("{body} · edge {index}"), "a body edge among sketch curves"),
        Sel::SketchCurve { id, sketch } => (curve_name(s, sketch.or(s.active_sketch), id), "a sketch curve among body edges"),
        Sel::ExternalSketchCurve { sketch, id } => (curve_name(s, Some(*sketch), id), "a sketch curve among body edges"),
        _ => return EITHER.into(),
    };
    format!("{EITHER}: {name} is {is}, remove it from the path")
}

/// Why a path of edges of more than one body is refused. The odd edge is one of the body with
/// the fewest picks, the last picked of those (#39616).
fn two_bodies(edges: &[&Sel]) -> String {
    const ONE: &str = "the path's edges must be of one body";
    let of = |x: &Sel| if let Sel::Edge { body, .. } = x { Some(body.clone()) } else { None };
    let odd = edges.iter().rev().min_by_key(|x| edges.iter().filter(|y| of(y) == of(x)).count());
    match odd {
        Some(Sel::Edge { body, index, .. }) => format!("{ONE}: {body} · edge {index} is on another body, remove it from the path"),
        _ => ONE.into(),
    }
}

/// A sketch curve as a picked item's chip names it, with its sketch.
fn curve_name(s: &Session, sketch: Option<u64>, id: &str) -> String {
    match sketch.and_then(|sketch| s.doc.feature(sketch)) {
        Some(sketch) => tr!("dialog.selection_external_curve", sketch = &sketch.name, id = id).to_string(),
        None => id.to_string(),
    }
}

/// The sketch a sweep's profile is in, when the profile is picked: the sketch of the
/// profile's regions, or the sketch of the curves picked as the profile. `None` when the
/// profile is not picked yet, or when it is in two sketches at once.
pub fn profile_sketch(items: &[Sel], active: Option<u64>) -> Option<u64> {
    let mut sketch: Option<u64> = None;
    for x in items {
        let sk = match x {
            Sel::Profile { sketch, .. } => Some(*sketch),
            Sel::SketchCurve { sketch, .. } => (*sketch).or(active),
            _ => None,
        };
        let Some(sk) = sk else { continue };
        if sketch.is_some_and(|s| s != sk) {
            return None;
        }
        sketch = Some(sk);
    }
    sketch
}

/// A feature's stored rails as one selection per rail (`active`: the sketch being edited).
pub fn rail_sels(rails: &[SweepRail], active: Option<u64>) -> Vec<Vec<Sel>> {
    let pick = |r: &SweepRail, entry: &PathEntry| {
        let (sketch, id) = entry.split(r.sketch);
        crate::selection::curve_pick(id, sketch.0, active)
    };
    rails.iter().map(|r| r.curves.iter().map(|entry| pick(r, entry)).collect()).collect()
}

/// A sweep dialog's pick inputs, the active one, and what its hidden ones held.
pub(crate) struct Picks<'a> {
    pub inputs: &'a mut Vec<SelInput>,
    pub active: &'a mut usize,
    pub drafts: &'a mut ModeDrafts,
}

/// The option rows; true when Enter was pressed in a field.
pub(crate) fn rows(host: &mut impl ToolBody, o: &mut SweepOpts, picks: Picks, id: &str) -> bool {
    let enter = orientation_row(host, o, picks, id);
    advanced_rows(host, o, id) || enter
}

/// The Orientation row, first of [`rows`], with the faces and the angle of Square to Faces under
/// it: a feature's own rows (its operation) go between it and [`advanced_rows`], above the
/// collapsed section. True when Enter was pressed in a field.
pub(crate) fn orientation_row(host: &mut impl ToolBody, o: &mut SweepOpts, picks: Picks, id: &str) -> bool {
    render(host, [Field::choice(&format!("{id}_orient"), "Orientation", &mut o.orientation, &ORIENTATIONS).reveals(&[PATH_FACES])]);
    let on = o.orientation == SQUARE_TO_FACES;
    let next = *picks.active;
    picks.drafts.pick_as(picks.inputs, picks.active, PATH_FACES, faces_input, on);
    // The faces are the next pick only once the profile and the path before them are picked.
    if on && picks.inputs.iter().take(2).any(|i| i.items.is_empty()) {
        *picks.active = next;
    }
    on && render(host, [Field::expr("angle_to_faces", "Angle to Faces", &mut o.angle_to_faces, "").with_help(tr!("ui.sweep_angle_to_faces_tip"))])
}

/// The collapsed Advanced section of [`rows`]; true when Enter was pressed in a field.
pub fn advanced_rows(host: &mut impl ToolBody, o: &mut SweepOpts, id: &str) -> bool {
    render(
        host,
        [Field::section(
            id,
            "Advanced",
            false,
            vec![
                Field::expr("twist", "Twist", &mut o.twist, ""),
                Field::positive("end_scale", "End Scale", &mut o.scale, ""),
                rail_fit_field(&format!("{id}_rail_fit"), &mut o.rail_fit),
            ],
        )],
    )
}

/// The Rail Fit row: `fit` an index into [`RAIL_FITS`].
pub fn rail_fit_row(host: &mut impl ToolBody, id: &str, fit: &mut usize) {
    render(host, [rail_fit_field(&format!("{id}_rail_fit"), fit)]);
}

/// The Rail Fit choice, saying on hover what each fit does: `fit` an index into [`RAIL_FITS`].
fn rail_fit_field<'a>(id: &'a str, fit: &'a mut usize) -> Field<'a> {
    Field::choice(id, "Rail Fit", fit, &RAIL_FITS).with_help(tr!("ui.rail_fit_tip"))
}

/// A stored rail fit as an index into [`RAIL_FITS`].
pub fn rail_fit_index(fit: RailFit) -> usize {
    usize::from(fit == RailFit::Stretch)
}

/// What a loft's rail rows pick, in combo order: guide rails through the sections' outlines,
/// or the centerline the loft follows (#20229).
const RAIL_TYPES: [&str; 2] = ["Guide", "Centerline"];

/// The Rail Type row of the Loft dialog: `rail_type` an index into [`RAIL_TYPES`].
pub fn rail_type_row(host: &mut impl ToolBody, id: &str, rail_type: &mut usize) {
    render(host, [Field::choice(&format!("{id}_rail_type"), "Rail Type", rail_type, &RAIL_TYPES)]);
}

/// The index into [`RAIL_TYPES`] of a loft that has a centerline, or has none.
pub fn rail_type_index(centerline: bool) -> usize {
    usize::from(centerline)
}

/// Whether the rail type (an index into [`RAIL_TYPES`]) is the centerline.
pub fn is_centerline(rail_type: usize) -> bool {
    rail_type == 1
}

/// Turns the `rails` that [`rail_params`] added to `p` into the loft's `centerline`: the one
/// chain picked. A centerline has no fit.
pub fn rails_as_centerline(p: &mut Value) -> Result<(), String> {
    let Some(params) = p.as_object_mut() else { return Ok(()) };
    params.remove("rail_fit");
    let picked = match params.remove("rails") {
        Some(Value::Array(picked)) => picked,
        _ => Vec::new(),
    };
    match <[Value; 1]>::try_from(picked) {
        Ok([chain]) => {
            params.insert("centerline".into(), chain);
            Ok(())
        }
        Err(picked) if picked.is_empty() => Err("pick the centerline's curves in the Rail row".into()),
        Err(_) => Err("a centerline is one chain of curves: clear the other rail rows".into()),
    }
}

/// A rail with edges of a body among its pieces: the edges as `{edge, body}`, the other curves
/// each with its sketch, in the order picked.
fn rail_with_edges(app: &SolveApp, sels: &[Sel]) -> Result<Value, String> {
    let mut pieces = Vec::with_capacity(sels.len());
    for sel in sels {
        match sel {
            Sel::Edge { body, point, .. } => pieces.push(json!({"edge": crate::selection::point_value(*point), "body": body})),
            Sel::SketchCurve { id, .. } => {
                let sketch = crate::dialogs::picks_sketch(app, std::slice::from_ref(sel), None).ok_or("each rail's curves must be in one sketch")?;
                pieces.push(json!({"sketch": sketch, "curve": id}));
            }
            _ => {}
        }
    }
    Ok(json!({"curves": pieces}))
}

/// The picked rails (each in the sketch its curves are in) and the fit (`fit`, an index into
/// [`RAIL_FITS`]), added to `p`; whether any rail was picked. A rail picked in several sketches
/// (#15267) is in its first curve's sketch, and each curve of another sketch is given with that
/// sketch. An edge of a body is given as the edge, which the command includes in a sketch.
pub fn rail_params(app: &SolveApp, fit: usize, rails: &[&[Sel]], p: &mut Value) -> Result<bool, String> {
    let mut given = Vec::new();
    for sels in rails.iter().copied() {
        if sels.iter().any(|x| matches!(x, Sel::Edge { .. })) {
            given.push(rail_with_edges(app, sels)?);
            continue;
        }
        let curves: Vec<String> = sels.curve_ids();
        if curves.is_empty() {
            continue;
        }
        // The curves of one sketch are looked up together, as before: an id two sketches share
        // is the one of the sketch that holds the whole rail.
        if let Some(sketch) = crate::dialogs::picks_sketch(app, sels, None) {
            given.push(json!({"sketch": sketch, "curves": curves}));
            continue;
        }
        let mut pieces: Vec<(&String, u64)> = Vec::new();
        for sel in sels {
            let Sel::SketchCurve { id, .. } = sel else { continue };
            let sketch = crate::dialogs::picks_sketch(app, std::slice::from_ref(sel), None).ok_or("each rail's curves must be in one sketch")?;
            pieces.push((id, sketch));
        }
        let Some(&(_, sketch)) = pieces.first() else { continue };
        let curves: Vec<Value> =
            pieces.into_iter().map(|(id, sk)| if sk == sketch { json!(id) } else { json!({"sketch": sk, "curve": id}) }).collect();
        given.push(json!({"sketch": sketch, "curves": curves}));
    }
    if given.is_empty() {
        return Ok(false);
    }
    p["rails"] = json!(given);
    if fit == 1 {
        p["rail_fit"] = json!("stretch");
    }
    Ok(true)
}

/// The options as command parameters, added to `p`: the orientation, and the twist and end
/// scale when they change anything; with rails picked, the rails (each in the sketch its curves
/// are in) and the fit instead. `inputs` are the dialog's pick inputs: the direction third, the
/// rails after it.
pub fn params(app: &SolveApp, o: &SweepOpts, inputs: &[SelInput], p: &mut Value) -> Result<(), String> {
    let items = |i: usize| inputs.get(i).map_or(&[][..], |input| input.items.as_slice());
    let picked = items(2).first();
    // Rails set the profile's turn and size: the other options don't apply. Faces picked for it to
    // stand square to are not dropped unsaid: they go with the rails, and the sweep refuses the two.
    if rail_params(app, o.rail_fit, &[items(3), items(4)], p)? {
        if o.orientation == SQUARE_TO_FACES {
            p["orientation"] = faces_param(picked_faces(inputs), &o.angle_to_faces)?;
        }
        return Ok(());
    }
    match o.orientation {
        0 => {}
        1 => p["orientation"] = json!("parallel"),
        SQUARE_TO_FACES => p["orientation"] = faces_param(picked_faces(inputs), &o.angle_to_faces)?,
        _ => {
            let d = match (picked, o.direction) {
                (Some(x), _) => crate::dialogs::picked_axis(app, x).ok_or("the direction must be an axis, a sketch line or a straight edge")?.1,
                (None, Some(d)) => d,
                (None, None) => return Err("select a direction (an axis, a sketch line or a straight edge) for the profile to follow".into()),
            };
            p["orientation"] = json!([d.x, d.y, d.z]);
        }
    }
    let twist = o.twist.trim();
    if !twist.is_empty() && twist != NO_TWIST {
        p["twist"] = json!(twist);
    }
    let scale = o.scale.trim();
    if !scale.is_empty() && scale != NO_SCALE {
        p["scale"] = json!(scale);
    }
    Ok(())
}

/// The `orientation` of a sweep square to the picked `faces`, turned by `angle` at its start.
fn faces_param(faces: &[Sel], angle: &str) -> Result<Value, String> {
    let picks: Vec<(&String, Value)> = faces
        .iter()
        .filter_map(|x| if let Sel::Face { body, point, .. } = x { Some((body, crate::selection::point_value(*point))) } else { None })
        .collect();
    let Some((body, _)) = picks.first() else { return Err("select the faces the path lies on".into()) };
    if picks.iter().any(|(b, _)| b != body) {
        return Err("the faces the path lies on must be of one body".into());
    }
    let mut on = json!({"body": body, "faces": picks.iter().map(|(_, p)| p.clone()).collect::<Vec<_>>()});
    let angle = angle.trim();
    if !angle.is_empty() && angle != AS_DRAWN {
        on["angle"] = json!(angle);
    }
    Ok(on)
}
