//! Cut Mesh's dialog: the mesh body, the plane, which sides stay and whether the cut is filled, and
//! what its preview shows of the cut: the loops, the triangles that fill them, the way the plane
//! faces and the contours that can't be filled. The cut itself is `mesh.cut`'s
//! (`engine/cmd/mesh.rs`), worked out beside the window like every preview.

use cad_geom::label_place::{direction, polar};
use cad_values::{Vec2, Vec3};
use egui::{Color32, Painter, Shape, Stroke};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{Document, FeatureKind, MeshCutKeep, apply_point, apply_vector};
use solidcraft_engine::kernel::MeshCutOpen;
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Registration, Route, Visit};

use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{Dialog, Kind};
use crate::tool_form::{Content, Control, Field, Report};

/// The sides to keep, as the dialog lists them and as `mesh.cut` takes them.
pub(crate) const KEEP: [(&str, &str); 3] = [("ui.mesh_cut.both", "both"), ("ui.mesh_cut.positive", "positive"), ("ui.mesh_cut.negative", "negative")];

/// Why a contour can't be filled, and the message that counts such contours.
const REASONS: [(MeshCutOpen, &str); 5] = [
    (MeshCutOpen::Chain, "ui.mesh_cut.open_chain"),
    (MeshCutOpen::Branch, "ui.mesh_cut.open_branch"),
    (MeshCutOpen::Winding, "ui.mesh_cut.open_winding"),
    (MeshCutOpen::Hole, "ui.mesh_cut.open_hole"),
    (MeshCutOpen::Unclear, "ui.mesh_cut.open_unclear"),
];

/// The most triangles of a fill drawn on the model each frame; past it the loops show the cut.
const MOST_DRAWN: usize = 20_000;

/// A contour of the cut, in the world.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Rim {
    pub points: Vec<Vec3>,
    pub closed: bool,
    pub open: Option<MeshCutOpen>,
}

/// What a previewed Cut Mesh found.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Found {
    /// The mesh body cut, hidden while its pieces show.
    pub source: String,
    /// Each kept side's triangles.
    pub positive: Option<usize>,
    pub negative: Option<usize>,
    /// Closed loops, and the triangles that fill them on each side.
    pub loops: usize,
    pub cap_triangles: usize,
    /// How many contours can't be filled, for each of [`REASONS`].
    pub open: [usize; REASONS.len()],
    /// The contours and the fill at every place the mesh body stands.
    pub rims: Vec<Rim>,
    pub caps: Vec<[Vec3; 3]>,
    /// A point of the cut and the way its positive side lies, at every place.
    pub facing: Vec<(Vec3, Vec3)>,
}

/// What feature `id` of a preview found, placed as `shown` places its component. `None` for another
/// feature.
fn found(shown: &Document, preview: &solidcraft_engine::Preview, id: u64) -> Option<Found> {
    let state = &preview.model.result(id)?.state;
    let report = state.mesh_cuts.get(&id)?;
    let component = preview.doc.feature(id)?.component;
    let count = |name: &Option<String>| Some(state.body(name.as_deref()?)?.body.triangle_mesh()?.1.len());
    let mut out = Found {
        source: report.source.clone(),
        positive: count(&report.positive),
        negative: count(&report.negative),
        loops: report.rims.iter().filter(|rim| rim.closed).count(),
        cap_triangles: report.caps.len(),
        open: REASONS.map(|(why, _)| report.rims.iter().filter(|rim| rim.open == Some(why)).count()),
        rims: Vec::new(),
        caps: Vec::new(),
        facing: Vec::new(),
    };
    let middle = report.middle();
    let mut place = |m: &solidcraft_engine::doc::Mat| {
        out.rims.extend(report.rims.iter().map(|rim| Rim {
            points: rim.points.iter().map(|p| apply_point(m, *p)).collect(),
            closed: rim.closed,
            open: rim.open,
        }));
        if out.caps.len() + report.caps.len() <= MOST_DRAWN {
            out.caps.extend(report.caps.iter().map(|t| t.map(|p| apply_point(m, p))));
        }
        out.facing.extend(middle.map(|p| (apply_point(m, p), apply_vector(m, report.normal))));
    };
    if component == 0 {
        place(&solidcraft_engine::doc::IDENTITY);
    } else {
        shown.placements().iter().filter(|(owner, ..)| *owner == component).for_each(|(_, _, m)| place(m));
    }
    Some(out)
}

/// Notes on `built` what the preview's cut found. The pieces lie where the mesh body does, which
/// would cover them, so it is hidden while they show.
pub(crate) fn note(built: &mut crate::preview::Built, shown: &Document, preview: &solidcraft_engine::Preview) {
    let features = preview.replies.iter().filter_map(|reply| reply.get("feature").and_then(serde_json::Value::as_u64));
    let Some(cut) = features.into_iter().find_map(|id| found(shown, preview, id)) else { return };
    let bodies = preview.before.bodies.iter().filter(|body| body.definition_name() == cut.source).map(|body| body.name.clone());
    built.replaced.extend(bodies);
    built.mesh_cut = Some(cut);
}

/// The dialog's rows under its picks.
fn fields<'a>(keep: &'a mut usize, flip: &'a mut bool, cap: &'a mut bool) -> [Field<'a>; 3] {
    [
        Field::choice("keep", "ui.mesh_cut.keep", keep, &["ui.mesh_cut.both", "ui.mesh_cut.positive", "ui.mesh_cut.negative"])
            .with_help(tr!("ui.mesh_cut.keep_tip")),
        Field::toggle("flip", "ui.mesh_cut.flip", flip),
        Field::toggle("cap", "ui.mesh_cut.cap", cap).with_help(tr!("ui.mesh_cut.cap_tip")),
    ]
}

/// The dialog's rows, and under them what the preview shown found.
pub(crate) fn rows(app: &SolveApp, host: &mut impl ToolBody, (keep, flip, cap): (&mut usize, &mut bool, &mut bool)) -> bool {
    let enter = render(host, fields(keep, flip, cap));
    summary(app, host, *cap);
    enter
}

/// The tool's definition (`tools::REGISTRATIONS`): every input of `mesh.cut` is one of the dialog's
/// rows or picks, or a name only a script gives.
pub(crate) fn registration() -> Result<Registration, String> {
    let boundary = NodeId::new("mesh.cut").map_err(|e| e.to_string())?;
    let at = |id: &str| boundary.child(id).map_err(|e| e.to_string());
    let (mut keep, mut flip, mut cap) = (0, false, false);
    let mut clicks = [false; 4];
    let [body_pick, body_clear, plane_pick, plane_clear] = &mut clicks;
    let pick = |id: &'static str, label: &'static str, pick, clear| {
        let handles = ["", ""];
        Field::control(id, Control::Pick { label, text: "", active: false, filled: false, tip: "", clear_tip: "", handles, pick, clear })
    };
    let picks = [pick("body", "Mesh body", body_pick, body_clear), pick("plane", "Plane", plane_pick, plane_clear)];
    let script =
        |parameter| Input { parameter: Some(parameter), route: Route::System { reason: "a script names what it makes; the browser renames it" } };
    let inputs = [
        Input { parameter: Some("body"), route: Route::Pick(at("body")?) },
        Input { parameter: None, route: Route::PickGroup { field: at("plane")?, role: at("cutting_plane")?, parameters: PLANE_INPUTS } },
        Input { parameter: Some("keep"), route: Route::Panel(at("keep")?) },
        Input { parameter: Some("flip"), route: Route::Panel(at("flip")?) },
        Input { parameter: Some("cap"), route: Route::Panel(at("cap")?) },
        script("name"),
        script("body_name"),
        script("body_names"),
        script("body_names[]"),
        script("participants"),
        script("participants[]"),
    ];
    let key = NodeId::new("cut").map_err(|e| e.to_string())?;
    let rows = fields(&mut keep, &mut flip, &mut cap);
    let mode = Visit::new(boundary.clone()).batch(&picks)?.batch(&rows)?.finish(key, &inputs, None)?;
    Ok(Registration::Interactive { command: "mesh.cut", boundary, modes: vec![mode], inventory: None })
}

/// What a picked plane gives `mesh.cut`: one pick, in the forms its schema lists.
const PLANE_INPUTS: &[&str] = &[
    "plane",
    "plane.body",
    "plane.fixed",
    "plane.index",
    "plane.path[]",
    "plane.face[]",
    "plane.face.x",
    "plane.face.y",
    "plane.face.z",
    "plane.origin[]",
    "plane.origin.x",
    "plane.origin.y",
    "plane.origin.z",
    "plane.x_dir[]",
    "plane.x_dir.x",
    "plane.x_dir.y",
    "plane.x_dir.z",
    "plane.y_dir[]",
    "plane.y_dir.x",
    "plane.y_dir.y",
    "plane.y_dir.z",
];

/// What the preview shown found, as the lines under the fields: the counts, then each reason for
/// contours that can't be filled.
pub(crate) fn report_lines(found: &Found, capped: bool) -> (Vec<(&'static str, String)>, Vec<String>) {
    let line = |id: &'static str, count: usize| (id, solidcraft_ui_text::format(id, &[("count", &count.to_string())]));
    let mut lines = vec![line("ui.mesh_cut.loops", found.loops)];
    if capped {
        lines.push(line("ui.mesh_cut.fill", found.cap_triangles));
    }
    lines.extend(found.positive.map(|n| line("ui.mesh_cut.positive_triangles", n)));
    lines.extend(found.negative.map(|n| line("ui.mesh_cut.negative_triangles", n)));
    let open = REASONS.iter().zip(found.open).filter(|(_, count)| *count > 0).map(|((_, id), count)| line(id, count).1).collect();
    (lines, open)
}

/// The lines of [`report_lines`] under the fields while a preview is up.
fn summary(app: &SolveApp, host: &mut impl ToolBody, capped: bool) {
    let Some(found) = app.preview.mesh_cut.as_ref().filter(|_| app.preview.error.is_none()) else { return };
    let (lines, open) = report_lines(found, capped);
    // First, so a low window does not hide what the cut leaves open.
    if !open.is_empty() {
        let text = open.join("\n");
        render(host, [Field::warning("mesh_cut_open", &text)]);
    }
    let lines: Vec<Report> = lines.into_iter().map(|(id, line)| Report::line(id, line)).collect();
    render(host, [Field::content("mesh_cut_summary", Content::Report(&lines))]);
}

/// The dialog's `mesh.cut`, with its plane given as `plane`.
pub(crate) fn params(body: &str, plane: serde_json::Value, keep: usize, flip: bool, cap: bool) -> serde_json::Value {
    let keep = KEEP.get(keep).map_or("both", |(_, value)| value);
    serde_json::json!({"body": body, "plane": plane, "keep": keep, "flip": flip, "cap": cap})
}

/// The dialog's kind for a saved cut's settings.
pub(crate) fn kind_of(keep: MeshCutKeep, flip: bool, cap: bool) -> Kind {
    let keep = match keep {
        MeshCutKeep::Both => 0,
        MeshCutKeep::Positive => 1,
        MeshCutKeep::Negative => 2,
    };
    Kind::MeshCut { keep, flip, cap }
}

/// A new dialog for the command.
pub(crate) fn dialog() -> Dialog {
    use crate::selection::{BODIES, PLANAR_FACES, PLANES, SelInput};
    Dialog::new(
        kind_of(MeshCutKeep::Both, false, false),
        vec![SelInput::new("Mesh body", BODIES, false), SelInput::new("Plane", PLANES | PLANAR_FACES, false)],
    )
}

/// The mesh body a saved cut was made from, as the dialog picks it.
pub(crate) fn body_of(kind: &FeatureKind) -> Option<Sel> {
    let FeatureKind::MeshCut { body, .. } = kind else { return None };
    Some(Sel::Body { name: body.to_string() })
}

/// The cut on the model while its dialog is open: the fill, the loops, the contours that can't be
/// filled with their ends, and an arrow to the positive side.
pub(crate) fn draw(app: &SolveApp, painter: &Painter, proj: &crate::viewport::Proj) {
    let Some(found) = app.preview.mesh_cut.as_ref() else { return };
    if !app.preview.active || !matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::MeshCut { .. })) {
        return;
    }
    let t = solidcraft_theme::Tokens::get();
    let caps: Vec<_> = found
        .caps
        .iter()
        .filter_map(|corners| match corners.map(|p| proj.to_screen(p)) {
            [Some(a), Some(b), Some(c)] => Some([a, b, c]),
            _ => None,
        })
        .collect();
    painter.extend(cap_shapes(&caps, t.sel_edge));
    for rim in &found.rims {
        let stroke = Stroke::new(2.0, if rim.open.is_some() { t.warning } else { t.sel_edge });
        for line in screen_lines(&rim.points, rim.closed, proj) {
            // The ends of a contour that does not close show where the mesh is open.
            if !rim.closed {
                for end in [line.first(), line.last()].into_iter().flatten() {
                    painter.circle(*end, 4.0, stroke.color, Stroke::new(1.0, Color32::WHITE));
                }
            }
            painter.add(Shape::line(line, stroke));
        }
    }
    for (at, normal) in &found.facing {
        let (Some(from), Some(ahead)) = (proj.to_screen(*at), proj.to_screen(*at + *normal)) else { continue };
        let along = ahead - from;
        // Seen along the plane's normal there is no way to point.
        if along.length() > 1e-3 {
            let shown = polar(direction(Vec2::new(along.x.into(), along.y.into())), ARROW);
            painter.arrow(from, egui::vec2(shown.x as f32, shown.y as f32), Stroke::new(2.0, t.sel_edge));
        }
    }
}

/// The most triangles of a fill shown with their edges: more would merge into a surface.
const EDGES_SHOWN: usize = 1000;

/// The triangles that fill a cut, with their edges. Each edge is a line of its own: a fill has
/// triangles as thin as a hair, and an outline's joined corners would stick out of them far across
/// the view.
pub(crate) fn cap_shapes(triangles: &[[egui::Pos2; 3]], color: Color32) -> Vec<Shape> {
    let mut fill = egui::Mesh::default();
    for corners in triangles {
        let Ok(first) = u32::try_from(fill.vertices.len()) else { break };
        for p in corners {
            fill.colored_vertex(*p, color.gamma_multiply(0.25));
        }
        fill.add_triangle(first, first + 1, first + 2);
    }
    let mut shapes = vec![Shape::mesh(fill)];
    if triangles.len() <= EDGES_SHOWN {
        let stroke = Stroke::new(0.75, color.gamma_multiply(0.6));
        shapes.extend(triangles.iter().flat_map(|[a, b, c]| [[*a, *b], [*b, *c], [*c, *a]]).map(|edge| Shape::line_segment(edge, stroke)));
    }
    shapes
}

/// The arrow's length on the screen.
const ARROW: f64 = 44.0;

/// A contour's lines on the screen, broken where it leaves the view, without the points a scan has
/// closer together than a pixel shows.
fn screen_lines(points: &[Vec3], closed: bool, proj: &crate::viewport::Proj) -> Vec<Vec<egui::Pos2>> {
    let ring: Vec<_> = points.iter().chain(points.first().filter(|_| closed)).map(|p| proj.to_screen(*p)).collect();
    ring.split(Option::is_none)
        .map(|run| {
            let run: Vec<_> = run.iter().flatten().map(|p| Vec2::new(p.x.into(), p.y.into())).collect();
            cad_geom::polyline::thinned(&run, 0.75).into_iter().map(|p| egui::pos2(p.x as f32, p.y as f32)).collect::<Vec<_>>()
        })
        .filter(|line| line.len() > 1)
        .collect()
}
