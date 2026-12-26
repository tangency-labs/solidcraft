//! Cell Grid (`solid.cell_grid`): the sketch's profiles to fill, the bodies to cut, the cell and
//! the grid. The command checks the values. A row for an option the command gains later is one
//! field here, one row in [`rows`] and one key in [`commands`] and [`for_feature`].
use crate::dialogs::tool_body::{ToolBody, render};
use crate::tool_form::Field;
use crate::{
    SolveApp,
    dialogs::{Kind, shown_expr},
    selection::{BODY_OR_FEATURE, PROFILES, SelInput, SelectionExt as _},
};
use cad_values::Vec3;
use serde_json::{Map, Value, json};
use solidcraft_engine::{
    Sel,
    doc::{CellGridMode, Direction, FeatureKind, ProfileSel, expr::Kind as ValueKind},
    geom::Vec3Geom as _,
};
use solidcraft_feature_cell_grid::data::{CellShape, Clip, DotGrid};

/// The command's keywords, in the order of the choice rows.
const SHAPES: [&str; 7] = ["hexagon", "square", "triangle", "circle", "polygon", "sketch", "voronoi"];
/// The index of the sketched cell in [`SHAPES`].
const SKETCH_SHAPE: usize = 5;
const DOT_GRIDS: [&str; 2] = ["hexagonal", "square"];
const CLIPS: [&str; 3] = ["whole", "snap", "free"];
/// The keep-outs' clip: the first choice leaves `keepout_clip` out (the same as the field's clip),
/// the others are [`CLIPS`] one place on.
const KEEPOUT_CLIPS: [Option<&str>; 4] = [None, Some("whole"), Some("snap"), Some("free")];
/// What the feature does with its cells; the first is the default.
const MODES: [&str; 2] = ["cut", "raised"];
const DIRECTIONS: [&str; 3] = ["positive", "negative", "symmetric"];
/// How far [`sync_direction`] looks for material on each side of the sketch.
const PROBE: &str = "0.02 mm";
/// The most profiles [`sync_direction`] looks at: a sketch of many regions would hold the window up.
const PROBED_PROFILES: usize = 64;
/// The inputs, in order: the profiles (their sketch and keep-outs), the bodies, the anchor, the
/// cell's profile (a sketched cell only: its sketch is the cell sketch).
const PROFILES_INPUT: usize = 0;
const BODIES_INPUT: usize = 1;
const ANCHOR_INPUT: usize = 2;
const CELL_INPUT: usize = 3;
/// The dialog's own note (not a command key) of the point the anchor field was filled with when
/// the dialog opened on a stored grid: a field still holding it is not a new pick.
const ANCHOR_SHOWN: &str = "anchor_shown";
/// The user changed input `i` (a pick, a box, a removed row, a cleared chip): once the anchor is
/// touched, even a pick at the point it showed is a new anchor, not the stored expressions.
pub(crate) fn input_touched(kind: &Kind, extra: &mut Map<String, Value>, i: usize) {
    if matches!(kind, Kind::CellGrid(_)) && i == ANCHOR_INPUT {
        extra.remove(ANCHOR_SHOWN);
    }
}

/// A corner, the origin or a snap point (an edge's middle or end, a hole's centre), each picked as
/// a vertex with its point; a sketch point; a construction point.
const ANCHOR_PICKS: crate::selection::Accept = crate::selection::VERTICES
    | crate::selection::ORIGIN
    | crate::selection::SNAP_POINTS
    | crate::selection::POINTS
    | crate::selection::CONSTRUCTION_POINTS;

#[derive(Clone, Debug)]
pub struct CellGrid {
    /// An index into [`MODES`].
    pub mode: usize,
    /// An index into [`SHAPES`].
    pub shape: usize,
    /// Sides of a polygon cell.
    pub sides: String,
    /// An index into [`DOT_GRIDS`]: where circle and polygon cells sit.
    pub dot_grid: usize,
    /// A whole number picking the pattern of Voronoi cells.
    pub seed: String,
    /// How far Voronoi cell centres move, 0 to 1.
    pub irregularity: String,
    /// Rounds each corner of a Voronoi cell.
    pub corner_radius: String,
    pub size: String,
    pub web: String,
    pub through_all: bool,
    pub depth: String,
    /// An index into [`DIRECTIONS`].
    pub direction: usize,
    /// The user set the direction, or the feature stores it: [`sync_direction`] leaves it alone.
    pub manual_dir: bool,
    /// On which sides of the sketch there is material (along its normal, against it), kept until
    /// what it depends on changes.
    material: Option<(u64, [bool; 2])>,
    /// An index into [`CLIPS`].
    pub clip: usize,
    /// An index into [`KEEPOUT_CLIPS`]: what a keep-out's edge does to the cells it crosses.
    pub keepout_clip: usize,
    /// With snapped cells, how many whole grid rows each straight field edge moves in.
    pub snap_inset: String,
    /// The clearance to the edges, with whole cells only.
    pub margin: String,
    pub angle: String,
    /// A sketched cell's distance between origins along a row, and between rows.
    pub pitch_x: String,
    pub pitch_y: String,
    /// How far each row shifts along the row, as a fraction of the X pitch.
    pub stagger: String,
    /// The sketched cell's turn about its own origin.
    pub cell_angle: String,
    /// Mirror every other sketched cell.
    pub flip: bool,
}

impl Default for CellGrid {
    fn default() -> Self {
        Self {
            mode: 0,
            shape: 0,
            sides: "8".into(),
            dot_grid: 0,
            seed: "0".into(),
            irregularity: "0.7".into(),
            corner_radius: "0 mm".into(),
            size: "6 mm".into(),
            web: "1.5 mm".into(),
            through_all: false,
            depth: "2 mm".into(),
            direction: 0,
            manual_dir: false,
            material: None,
            clip: 1,
            keepout_clip: 0,
            snap_inset: "0".into(),
            margin: "0 mm".into(),
            angle: "0 deg".into(),
            pitch_x: "10 mm".into(),
            pitch_y: "10 mm".into(),
            stagger: "0".into(),
            cell_angle: "0 deg".into(),
            flip: false,
        }
    }
}

impl CellGrid {
    /// Raised cells stand `depth` high: the command refuses them through all.
    fn raised(&self) -> bool {
        MODES.get(self.mode) == Some(&"raised")
    }

    /// Circle and polygon cells sit on a dot grid; the other shapes tile the plane.
    fn on_dots(&self) -> bool {
        matches!(SHAPES.get(self.shape), Some(&"circle" | &"polygon"))
    }

    fn is_voronoi(&self) -> bool {
        SHAPES.get(self.shape) == Some(&"voronoi")
    }

    /// The cell is a sketch of its own: no size, no snapped edges.
    fn sketched(&self) -> bool {
        self.shape == SKETCH_SHAPE
    }

    /// This form as the command takes it: a sketched cell refuses snapped cells (at the field and
    /// at the keep-outs), so a snap choice, kept from another shape, becomes whole cells.
    fn settled(&self) -> CellGrid {
        let mut c = self.clone();
        if c.sketched() {
            if CLIPS.get(c.clip) == Some(&"snap") {
                c.clip = 0;
            }
            if matches!(KEEPOUT_CLIPS.get(c.keepout_clip), Some(Some("snap"))) {
                c.keepout_clip = 0;
            }
        }
        c
    }

    /// The command takes a margin with whole cells only, at the field's edge and at the keep-outs:
    /// snapped and trimmed cells meet the edge.
    fn takes_margin(&self) -> bool {
        CLIPS.get(self.clip) == Some(&"whole") && matches!(KEEPOUT_CLIPS.get(self.keepout_clip), Some(None | Some("whole")))
    }

    /// The command moves the field's edges in by whole rows with snapped cells only.
    fn takes_snap_inset(&self) -> bool {
        CLIPS.get(self.clip) == Some(&"snap") && !self.sketched()
    }
}

const CELL_SKETCH: &str = "ui.cell_grid.cell_sketch";

fn inputs() -> Vec<SelInput> {
    vec![
        SelInput::new("ui.profiles", PROFILES, true),
        SelInput::new("ui.bodies", BODY_OR_FEATURE, true),
        // A short label keeps the form's label column narrow; the tip says what none means.
        SelInput::new("Anchor", ANCHOR_PICKS, false).tip("ui.cell_grid.anchor_tip"),
        // One profile: its sketch is the cell sketch. Shown with the Sketch shape only, under it.
        SelInput::new(CELL_SKETCH, PROFILES, false).tip("ui.cell_grid.cell_sketch_tip").follows_control(),
    ]
}

pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == "solid.cell_grid").then(|| (crate::length_input::defaults(&app.session.doc, Kind::CellGrid(CellGrid::default())), inputs()))
}

/// The pick rows to show, as runs of the dialog's inputs: the cell's profile only for a sketched cell.
pub fn shown_picks(c: &CellGrid) -> std::ops::Range<usize> {
    0..if c.sketched() { CELL_INPUT + 1 } else { CELL_INPUT }
}

pub fn rows(app: &SolveApp, host: &mut impl ToolBody, c: &mut CellGrid, _: &[SelInput]) -> bool {
    render(
        host,
        [Field::choice(
            "cell_grid_mode",
            tr!(app, "ui.cell_grid.mode"),
            &mut c.mode,
            &[tr!(app, "ui.cell_grid.cut"), tr!(app, "ui.cell_grid.raised")],
        )],
    );
    // The cell sketch shows with the Sketch shape only, right under Shape.
    let sketched = c.sketched();
    render(
        host,
        [Field::choice(
            "cell_grid_shape",
            tr!(app, "Shape"),
            &mut c.shape,
            &[
                tr!(app, "ui.cell_grid.hexagon"),
                tr!(app, "ui.perforate_square"),
                tr!(app, "ui.cell_grid.triangle"),
                tr!(app, "ui.circle"),
                tr!(app, "ui.polygon"),
                tr!(app, "ui.cell_grid.sketch"),
                tr!(app, "ui.cell_grid.voronoi"),
            ],
        )
        .reveals(if sketched { &[CELL_SKETCH] } else { &[] })],
    );
    if !sketched {
        host.hide_picks(&[CELL_SKETCH]);
    }
    let mut enter = false;
    if SHAPES.get(c.shape) == Some(&"polygon") {
        enter |= render(host, [Field::expr("c_sides", tr!(app, "ui.cell_grid.sides"), &mut c.sides, "")]);
    }
    if c.on_dots() {
        render(
            host,
            [Field::choice(
                "cell_grid_dot_grid",
                tr!(app, "ui.cell_grid.dot_grid"),
                &mut c.dot_grid,
                &[tr!(app, "ui.cell_grid.hexagonal"), tr!(app, "ui.perforate_square")],
            )],
        );
    }
    if c.is_voronoi() {
        enter |= render(host, [Field::expr("c_seed", tr!(app, "ui.cell_grid.seed"), &mut c.seed, "")]);
        enter |= render(host, [Field::expr("c_irregularity", tr!(app, "ui.cell_grid.irregularity"), &mut c.irregularity, "")]);
        enter |= render(host, [Field::expr("c_corner_radius", tr!(app, "ui.cell_grid.corner_radius"), &mut c.corner_radius, "")]);
    }
    if c.sketched() {
        enter |= render(host, [Field::expr("c_pitch_x", tr!(app, "ui.cell_grid.pitch_x"), &mut c.pitch_x, "")]);
        enter |= render(host, [Field::expr("c_pitch_y", tr!(app, "ui.cell_grid.pitch_y"), &mut c.pitch_y, "")]);
        enter |= render(host, [Field::expr("c_stagger", tr!(app, "ui.cell_grid.stagger"), &mut c.stagger, "")]);
        enter |= render(host, [Field::expr("c_cell_angle", tr!(app, "ui.cell_grid.cell_angle"), &mut c.cell_angle, "")]);
        render(host, [Field::toggle("c_flip", tr!(app, "ui.cell_grid.flip"), &mut c.flip)]);
    } else {
        enter |= render(host, [Field::expr("c_size", tr!(app, "ui.cell_grid.size"), &mut c.size, "")]);
    }
    enter |= render(host, [Field::expr("c_web", tr!(app, "ui.cell_grid.web"), &mut c.web, "")]);
    if !c.raised() {
        render(host, [Field::toggle("c_through_all", tr!(app, "ui.cell_grid.through_all"), &mut c.through_all)]);
    }
    if c.raised() || !c.through_all {
        enter |= render(host, [Field::expr("c_depth", tr!(app, "ui.depth"), &mut c.depth, "")]);
    }
    // Picking the direction already shown sets it too.
    let mut set = false;
    render(
        host,
        [Field::pick_choice(
            "cell_grid_direction",
            tr!(app, "ui.direction"),
            &mut c.direction,
            &[tr!(app, "ui.cell_grid.positive"), tr!(app, "ui.cell_grid.negative"), tr!(app, "ui.symmetric")],
            &mut set,
        )],
    );
    c.manual_dir |= set;
    if c.sketched() {
        // Snap is not offered: whole is 0 and free is 2 in [`CLIPS`], same, whole and free 0, 1
        // and 3 in [`KEEPOUT_CLIPS`].
        let previous_clip = usize::from(c.clip == 2);
        let mut clip = previous_clip;
        render(
            host,
            [Field::choice(
                "cell_grid_clip",
                tr!(app, "ui.cell_grid.clip"),
                &mut clip,
                &[tr!(app, "ui.cell_grid.whole"), tr!(app, "ui.cell_grid.free")],
            )],
        );
        if clip != previous_clip {
            c.clip = if clip == 1 { 2 } else { 0 };
        }
        let previous_keepout = match c.settled().keepout_clip {
            3 => 2,
            n => n.min(1),
        };
        let mut keepout = previous_keepout;
        render(
            host,
            [Field::choice(
                "cell_grid_keepout_clip",
                tr!(app, "ui.cell_grid.keepout_clip"),
                &mut keepout,
                &[tr!(app, "ui.cell_grid.same_as_clip"), tr!(app, "ui.cell_grid.whole"), tr!(app, "ui.cell_grid.free")],
            )],
        );
        if keepout != previous_keepout {
            c.keepout_clip = if keepout == 2 { 3 } else { keepout };
        }
    } else {
        render(
            host,
            [Field::choice(
                "cell_grid_clip",
                tr!(app, "ui.cell_grid.clip"),
                &mut c.clip,
                &[tr!(app, "ui.cell_grid.whole"), tr!(app, "ui.snap"), tr!(app, "ui.cell_grid.free")],
            )],
        );
        render(
            host,
            [Field::choice(
                "cell_grid_keepout_clip",
                tr!(app, "ui.cell_grid.keepout_clip"),
                &mut c.keepout_clip,
                &[tr!(app, "ui.cell_grid.same_as_clip"), tr!(app, "ui.cell_grid.whole"), tr!(app, "ui.snap"), tr!(app, "ui.cell_grid.free")],
            )],
        );
    }
    if c.takes_snap_inset() {
        enter |= render(host, [Field::expr("c_snap_inset", tr!(app, "ui.cell_grid.snap_inset"), &mut c.snap_inset, "")]);
    }
    if c.settled().takes_margin() {
        enter |= render(host, [Field::expr("c_margin", tr!(app, "Margin"), &mut c.margin, "")]);
    }
    enter |= render(host, [Field::expr("c_angle", tr!(app, "ui.angle"), &mut c.angle, "")]);
    enter
}

/// Until the user sets a direction, Cut goes into the part the sketch is on and Raised stands away
/// from it (#37557). With material on both sides, or on neither, it is along the sketch's normal.
pub(crate) fn sync_direction(app: &SolveApp, d: &mut crate::dialogs::Dialog) {
    let Kind::CellGrid(c) = &d.kind else { return };
    if c.manual_dir {
        return;
    }
    let picked = crate::selection::items(&d.inputs, PROFILES_INPUT).profiles();
    let Some(sketch) = picked.first().map(|(sketch, _)| *sketch) else { return };
    let mut profiles: Vec<usize> = picked.iter().filter(|(s, _)| *s == sketch).map(|(_, index)| *index).collect();
    // The order they were picked in never matters, also where only some are looked at.
    profiles.sort_unstable();
    let mut probe = json!({"sketch": sketch, "profiles": profiles, "distance": PROBE});
    let picked_bodies = crate::selection::items(&d.inputs, BODIES_INPUT);
    // The picked bodies, or those on screen: a hidden body doesn't choose the side.
    let bodies = crate::dialogs::resolve_sel_body_names(&app.session.doc, &crate::open_meshing::session_world(&app.session), picked_bodies);
    let bodies = if picked_bodies.is_empty() { solidcraft_engine::shown_scope(&app.session) } else { Some(bodies) };
    let none_shown = bodies.as_ref().is_some_and(Vec::is_empty);
    if let (Some(bodies), Value::Object(args)) = (bodies, &mut probe) {
        args.insert("participants".into(), json!(bodies));
    }
    // It classifies points against the bodies: asked again only when something changed.
    let key = crate::dialogs::auto_operation_key(app, &probe);
    let material = match c.material {
        Some((k, material)) if k == key => material,
        _ if none_shown => [false; 2],
        _ => ["positive", "negative"].map(|direction| {
            if let Value::Object(args) = &mut probe {
                args.insert("direction".into(), json!(direction));
            }
            // One profile at a time: the engine looks at the first one it is given.
            profiles.iter().take(PROBED_PROFILES).any(|profile| {
                if let Value::Object(args) = &mut probe {
                    args.insert("profiles".into(), json!([profile]));
                }
                solidcraft_engine::auto_operation(&app.session, &probe).ok().flatten() == Some("cut")
            })
        }),
    };
    let Kind::CellGrid(c) = &mut d.kind else { return };
    c.material = Some((key, material));
    // The material that makes it Reversed: behind the sketch for a cut, in front of it for raised cells.
    let reversed_by = if c.raised() { [true, false] } else { [false, true] };
    c.direction = usize::from(material == reversed_by);
}

pub fn commands(app: &SolveApp, c: &CellGrid, inputs: &[SelInput], extra: &Map<String, Value>) -> Result<Vec<(String, Value)>, String> {
    let c = &c.settled();
    let picked = crate::selection::items(inputs, PROFILES_INPUT).profiles();
    let Some(sketch) = picked.first().map(|(sketch, _)| *sketch) else { return Err(tr!(app, "error.cell_grid_profiles").into()) };
    // The command fills one sketch: profiles of a second sketch are refused, not dropped.
    if picked.iter().any(|(s, _)| *s != sketch) {
        return Err(tr!(app, "error.cell_grid_one_sketch").into());
    }
    let profiles: Vec<usize> = picked.iter().map(|(_, index)| *index).collect();
    let mut p = json!({
        "sketch": sketch,
        "profiles": profiles,
        "shape": SHAPES.get(c.shape).copied().unwrap_or("hexagon"),
        "web": c.web,
        "angle": c.angle,
        "clip": CLIPS.get(c.clip).copied().unwrap_or("snap"),
        "direction": DIRECTIONS.get(c.direction).copied().unwrap_or("positive"),
    });
    if let Value::Object(args) = &mut p {
        if c.sketched() {
            // The cell is the one profile picked: its sketch holds it. Size is not used.
            let cell = crate::selection::items(inputs, CELL_INPUT).profiles();
            let Some((cell_sketch, _)) = cell.first() else { return Err(tr!(app, "error.cell_grid_cell_sketch").into()) };
            args.insert("cell_sketch".into(), json!(cell_sketch));
            args.insert("pitch_x".into(), json!(c.pitch_x));
            args.insert("pitch_y".into(), json!(c.pitch_y));
            // The command's defaults (no stagger, no turn, not flipped) are left out.
            if !matches!(c.stagger.trim(), "" | "0") {
                args.insert("stagger".into(), json!(c.stagger));
            }
            if !matches!(c.cell_angle.trim(), "" | "0" | "0 deg" | "0deg" | "0°") {
                args.insert("cell_angle".into(), json!(c.cell_angle));
            }
            if c.flip {
                args.insert("flip".into(), json!(true));
            }
        } else {
            args.insert("size".into(), json!(c.size));
        }
        if SHAPES.get(c.shape) == Some(&"polygon") {
            args.insert("sides".into(), json!(c.sides));
        }
        if c.is_voronoi() {
            for (key, value) in [("seed", &c.seed), ("irregularity", &c.irregularity), ("corner_radius", &c.corner_radius)] {
                if !value.trim().is_empty() {
                    args.insert(key.into(), json!(value));
                }
            }
        }
        if c.on_dots() {
            args.insert("dot_grid".into(), json!(DOT_GRIDS.get(c.dot_grid).copied().unwrap_or("hexagonal")));
        }
        // Cut is the command's default: left out, as before the choice existed.
        if c.raised() {
            args.insert("mode".into(), json!("raised"));
        }
        if c.through_all && !c.raised() {
            args.insert("through_all".into(), json!(true));
        } else {
            args.insert("depth".into(), json!(c.depth));
        }
        if let Some(Some(keepout_clip)) = KEEPOUT_CLIPS.get(c.keepout_clip) {
            args.insert("keepout_clip".into(), json!(keepout_clip));
        }
        // 0 is the command's default: left out, a feature without an inset stays as it was.
        if c.takes_snap_inset() && !matches!(c.snap_inset.trim(), "" | "0") {
            args.insert("snap_inset".into(), json!(c.snap_inset));
        }
        if c.takes_margin() && !c.margin.trim().is_empty() {
            args.insert("margin".into(), json!(c.margin));
        }
        let target_items = crate::selection::items(inputs, BODIES_INPUT);
        let bodies = target_items.body_names();
        if !bodies.is_empty() {
            args.insert("targets".into(), json!(bodies));
        }
        let target_features = crate::dialogs::sel_feature_ids(target_items);
        if !target_features.is_empty() {
            args.insert("target_features".into(), json!(target_features));
        }
        // Editing: the stored anchor stays as typed (it may follow parameters) while the field
        // still holds the point it was filled with, even if a parameter has moved the anchor
        // since; a new pick replaces it, an empty field is the sketch origin.
        let kept = extra.get("anchor").filter(|kept| stored_point(app, kept).is_some());
        // The note is dropped when the user changes the anchor input (`input_touched`).
        let shown = extra.get(ANCHOR_SHOWN).and_then(point_of);
        match crate::selection::items(inputs, ANCHOR_INPUT).first() {
            Some(Sel::Vertex { body, point }) if body.is_empty() && kept.is_some() && shown.is_some_and(|s| s.dist(*point) < 1e-9) => {
                args.insert("anchor".into(), kept.cloned().unwrap_or_default());
            }
            Some(pick) => {
                let point = anchor_point(app, pick).ok_or_else(|| tr!(app, "error.cell_grid_anchor").to_string())?;
                args.insert("anchor".into(), crate::selection::point_value(point));
            }
            None => {}
        }
        // The cell's origin (kept as typed from a stored feature) is for a sketched cell only.
        for (k, v) in extra.iter().filter(|(k, _)| *k != "anchor" && *k != ANCHOR_SHOWN && (*k != "cell_origin" || c.sketched())) {
            args.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    Ok(vec![("solid.cell_grid".into(), p)])
}

pub fn for_feature(app: &SolveApp, kind: &FeatureKind) -> Option<(Kind, Vec<SelInput>, Map<String, Value>)> {
    let FeatureKind::CellGrid {
        sketch,
        profiles,
        mode,
        shape,
        sides,
        dot_grid,
        seed,
        irregularity,
        corner_radius,
        size,
        web,
        angle,
        anchor,
        cell_sketch,
        pitch_x,
        pitch_y,
        stagger,
        cell_angle,
        flip,
        cell_origin_x,
        cell_origin_y,
        clip,
        keepout_clip,
        snap_inset,
        margin,
        depth,
        through_all,
        direction,
        targets,
        target_features,
        grade_from,
        grade_range,
        grade_curve,
        size_far,
        web_far,
        depth_far,
        size_min,
        ..
    } = kind
    else {
        return None;
    };
    let length = |e: &solidcraft_engine::doc::Expr| shown_expr(e, ValueKind::Length);
    let defaults = CellGrid::default();
    let c = CellGrid {
        mode: match mode {
            CellGridMode::Cut => 0,
            CellGridMode::Raised => 1,
        },
        shape: match shape {
            _ if cell_sketch.is_some() => SKETCH_SHAPE,
            CellShape::Hexagon => 0,
            CellShape::Square => 1,
            CellShape::Triangle => 2,
            CellShape::Circle => 3,
            CellShape::Polygon => 4,
            CellShape::Voronoi => 6,
        },
        sides: sides.as_ref().map_or(defaults.sides, |e| shown_expr(e, ValueKind::Unitless)),
        dot_grid: usize::from(*dot_grid == DotGrid::Square),
        seed: seed.as_ref().map_or(defaults.seed, |e| shown_expr(e, ValueKind::Unitless)),
        irregularity: irregularity.as_ref().map_or(defaults.irregularity, |e| shown_expr(e, ValueKind::Unitless)),
        corner_radius: corner_radius.as_ref().map_or(defaults.corner_radius, length),
        size: size.as_ref().map_or(defaults.size.clone(), length),
        web: length(web),
        through_all: *through_all,
        depth: depth.as_ref().map_or(defaults.depth, length),
        direction: match direction {
            Direction::Positive => 0,
            Direction::Negative => 1,
            Direction::Symmetric => 2,
        },
        manual_dir: true,
        material: None,
        clip: match clip {
            Clip::Whole => 0,
            Clip::Snap => 1,
            Clip::Free => 2,
        },
        keepout_clip: match keepout_clip {
            None => 0,
            Some(Clip::Whole) => 1,
            Some(Clip::Snap) => 2,
            Some(Clip::Free) => 3,
        },
        snap_inset: snap_inset.as_ref().map_or(defaults.snap_inset, |e| shown_expr(e, ValueKind::Unitless)),
        margin: margin.as_ref().map_or(defaults.margin, length),
        angle: angle.as_ref().map_or(defaults.angle, |e| shown_expr(e, ValueKind::Angle)),
        pitch_x: pitch_x.as_ref().map_or(defaults.pitch_x, length),
        pitch_y: pitch_y.as_ref().map_or(defaults.pitch_y, length),
        stagger: stagger.as_ref().map_or(defaults.stagger, |e| shown_expr(e, ValueKind::Unitless)),
        cell_angle: cell_angle.as_ref().map_or(defaults.cell_angle, |e| shown_expr(e, ValueKind::Angle)),
        flip: *flip,
    };
    let mut inputs = inputs();
    let state = crate::open_meshing::session_world(&app.session);
    if let Some(input) = inputs.get_mut(PROFILES_INPUT) {
        let items = state.sketch(sketch.0).map(|ss| crate::dialogs::profile_indices(ss, profiles)).unwrap_or_default();
        input.items = items.into_iter().map(|index| Sel::Profile { sketch: sketch.0, index }).collect();
    }
    if let (Some(input), Some(id)) = (inputs.get_mut(CELL_INPUT), cell_sketch) {
        // The cell sketch holds one profile: the field shows it.
        let items = state.sketch(id.0).map(|ss| crate::dialogs::profile_indices(ss, &ProfileSel::All)).unwrap_or_default();
        input.items = items.into_iter().take(1).map(|index| Sel::Profile { sketch: id.0, index }).collect();
    }
    if let Some(input) = inputs.get_mut(BODIES_INPUT) {
        input.items = crate::dialogs::body_and_feature_sels(targets, target_features);
    }
    let mut extra = Map::new();
    // The grade has no fields in the form yet: it stays as stored, so editing a graded grid here
    // keeps its grade.
    if let Some(from) = grade_from {
        extra.insert(
            "grade_from".into(),
            match from {
                solidcraft_engine::doc::GradeFromRef::Point(id) => json!({ "point": id }),
                solidcraft_engine::doc::GradeFromRef::Curve(id) => json!({ "curve": id }),
            },
        );
    }
    for (key, value) in [("grade_range", grade_range), ("size_far", size_far), ("web_far", web_far), ("depth_far", depth_far), ("size_min", size_min)]
    {
        if let Some(e) = value {
            extra.insert(key.into(), json!(length(e)));
        }
    }
    if let Some(curve) = grade_curve {
        extra.insert("grade_curve".into(), json!(curve));
    }
    // The cell's origin is not a field of the form: it stays as typed.
    if let (Some(x), Some(y)) = (cell_origin_x, cell_origin_y) {
        extra.insert("cell_origin".into(), json!([length(x), length(y)]));
    }
    // The anchor may follow parameters: it is kept as typed, and the field shows its point, so
    // that clearing the field goes back to the sketch origin.
    if let Some(anchor) = anchor {
        let typed = json!(anchor.iter().map(length).collect::<Vec<_>>());
        if let (Some(input), Some(point)) = (inputs.get_mut(ANCHOR_INPUT), stored_point(app, &typed)) {
            input.items = vec![Sel::Vertex { body: String::new(), point }];
            extra.insert(ANCHOR_SHOWN.into(), crate::selection::point_value(point));
        }
        extra.insert("anchor".into(), typed);
    }
    Some((Kind::CellGrid(c), inputs, extra))
}

/// Where an anchor pick is: a vertex comes with its point; a sketch point and a construction
/// point are looked up in the model.
pub(crate) fn anchor_point(app: &SolveApp, pick: &Sel) -> Option<Vec3> {
    let world = crate::open_meshing::session_world(&app.session);
    match pick {
        Sel::Vertex { point, .. } => Some(*point),
        Sel::SketchPoint { id } => crate::canvas::sketch_point_at(app, &world, id),
        Sel::ConstructionPoint { name, feature } => {
            // The session's world already has a component's construction where it is placed. The
            // picked point by its id when the pick carries one: another can share its name (#28984).
            let solidcraft_engine::doc::construct::ConstructGeom::Point(p) =
                world.construct.iter().find(|c| feature.map_or(c.name == *name, |id| c.feature == id))?.geom
            else {
                return None;
            };
            Some(p)
        }
        _ => None,
    }
}

/// The point of a `[x, y, z]` of numbers.
fn point_of(value: &Value) -> Option<Vec3> {
    Some(Vec3::new(value.get(0)?.as_f64()?, value.get(1)?.as_f64()?, value.get(2)?.as_f64()?))
}

/// The point of a stored anchor, `[x, y, z]` as typed.
fn stored_point(app: &SolveApp, typed: &Value) -> Option<Vec3> {
    let coord = |i: usize| crate::length_input::eval(&app.session.doc, typed.get(i)?.as_str()?, ValueKind::Length).ok();
    Some(Vec3::new(coord(0)?, coord(1)?, coord(2)?))
}
