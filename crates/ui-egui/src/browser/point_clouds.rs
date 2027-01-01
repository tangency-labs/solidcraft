//! The Point Clouds folder of the Browser (#5151): an eye per cloud and for the folder, a menu,
//! and the Edit Point Cloud card: the file's units, the size of the dots (when some points are
//! dots), how the cloud is coloured (its colours, one colour, a ramp over a property, its range
//! on a track, or the palette of a label, with its legend), and its filters (a range on a track,
//! played with ▶ or Space, or the values of a label picked in its legend). Each track shows how
//! much of the cloud lies at each value, over what the other filters keep. The live edits of
//! one opening are one undo step.

use serde_json::{Value, json};
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::point_cloud::{
    COORDINATES, ColorBy, Column, Filter, Keep, MAX_FILTERS, Names, PLAIN, PointCloud, UNITS, Up, byte, label_color,
};
use solidcraft_engine::view::POINT_CLOUDS_FOLDER;

use super::{Actions, Row, Rows, Spec, is_open, node_row, rows_start_open, toggle, toggle_folder};
use crate::SolveApp;
use crate::context_menu::Target;
use crate::ui_kit;
use crate::ui_kit::{BackingTooltipExt as _, Item};

#[path = "point_cloud_tracks.rs"]
pub(crate) mod point_cloud_tracks;
#[path = "range_track.rs"]
mod range_track;
use point_cloud_tracks::{Ask, Paint, Tracks};
use range_track::{Part, Track, range_track};

/// Filters the GPU applies; the others are kept but not drawn.
pub const DRAWN_FILTERS: usize = solidcraft_viewport_gpu::view::FILTERS;

/// The Edit Point Cloud card: the cloud, where the undo history was when it opened, what it worked out once
/// for the cloud's data (the automatic height range, the number of dots), its tracks' bars, and
/// a filter playing.
#[derive(Clone, Debug)]
pub struct CloudPanel {
    pub cloud: ObjectId,
    pub(crate) start: crate::undo_merge::GestureStart,
    auto: Option<(usize, [u64; 16], Option<[f64; 2]>)>,
    dots: Option<([usize; 3], usize)>,
    tracks: Tracks,
    pub play: Option<Play>,
    strays: Option<Strays>,
}

/// What Find Stray Points found, until the spacing is worked out anew: the card offers its limit.
#[derive(Clone, Copy, Debug)]
struct Strays {
    /// The numbers of the property it is about.
    values: usize,
    /// The suggested limit (mm) and how many points lie above it.
    limit: Option<(f64, usize)>,
}

/// A range filter moving on its own: the part of it touched last moves forward (its upper end
/// unrolls, its band slides, its lower end wipes), across its track's loupe in [`PLAY_SECONDS`].
/// It is written to the design once, when it stops.
#[derive(Clone, Debug)]
pub struct Play {
    pub filter: usize,
    /// The property of that filter: filters are told by place, and a place changes hands when a
    /// filter before it goes.
    property: String,
    part: Part,
    /// When it last moved, and where it is exactly.
    at: f64,
    exact: [f64; 2],
    /// The range now (a whole-numbered property's ends whole).
    pub now: [f64; 2],
}

/// How long playing a filter across its track's loupe takes, in seconds: zooming in slows it.
const PLAY_SECONDS: f64 = 20.0;

/// The names of a cloud's tracks.
fn filter_key(cloud: ObjectId, k: usize) -> String {
    format!("point_cloud_{cloud}_filter_{k}")
}
fn colour_key(cloud: ObjectId) -> String {
    format!("point_cloud_{cloud}_colour")
}

impl Play {
    /// Start playing `part` of `range` within `span`, from the start again when it is at the end.
    fn new(filter: usize, property: String, part: Part, [lo, hi]: [f64; 2], span: [f64; 2], at: f64) -> Play {
        let exact = match part {
            Part::High if hi >= span[1] => [lo, lo],
            Part::Band if hi >= span[1] => [span[0], span[0] + hi - lo],
            Part::Low if lo >= hi => [span[0], hi],
            _ => [lo, hi],
        };
        Play { filter, property, part, at, exact, now: exact }
    }
    /// Move on to time `now` at `speed` units a second; whether it reached the end.
    fn step(&mut self, now: f64, speed: f64, span: [f64; 2], integer: bool) -> bool {
        let d = speed * (now - self.at).max(0.0);
        self.at = now;
        let [lo, hi] = self.exact;
        let (exact, end) = match self.part {
            Part::High => ([lo, (hi + d).min(span[1])], hi + d >= span[1]),
            Part::Low => ([(lo + d).min(hi), hi], lo + d >= hi),
            Part::Band => {
                let w = hi - lo;
                let start = (lo + d).min(span[1] - w);
                ([start, start + w], lo + d >= span[1] - w)
            }
        };
        self.exact = exact;
        self.now = if integer { exact.map(f64::floor) } else { exact };
        end
    }
}

impl CloudPanel {
    pub fn new(app: &SolveApp, cloud: ObjectId) -> Self {
        CloudPanel {
            cloud,
            start: crate::undo_merge::GestureStart::of(&app.session.undo),
            auto: None,
            dots: None,
            tracks: Tracks::default(),
            play: None,
            strays: None,
        }
    }
    /// The cloud's automatic height range, worked out again only when its points or placement
    /// change.
    fn auto_range(&mut self, c: &PointCloud) -> Option<[f64; 2]> {
        let key = (std::sync::Arc::as_ptr(c.points.values()).cast::<f32>() as usize, std::array::from_fn(|i| c.transform[i / 4][i % 4].to_bits()));
        match &self.auto {
            Some((p, t, r)) if (*p, *t) == key => *r,
            _ => {
                let r = c.auto_height_range();
                self.auto = Some((key.0, key.1, r));
                r
            }
        }
    }
    /// How many points are drawn as dots, worked out again only when the cloud's data change.
    fn dots(&mut self, c: &PointCloud) -> usize {
        let key = [
            std::sync::Arc::as_ptr(c.points.values()).cast::<f32>() as usize,
            std::sync::Arc::as_ptr(&c.complex.segments.0).cast::<u32>() as usize,
            std::sync::Arc::as_ptr(&c.complex.triangles.0).cast::<u32>() as usize,
        ];
        match self.dots {
            Some((k, n)) if k == key => n,
            _ => {
                let n = c.isolated_points();
                self.dots = Some((key, n));
                n
            }
        }
    }
    /// The range filter `k` of this card's cloud shows now, while it plays.
    pub fn playing(&self, cloud: ObjectId, k: usize) -> Option<[f64; 2]> {
        self.play.as_ref().filter(|p| self.cloud == cloud && p.filter == k).map(|p| p.now)
    }
}

/// Which numbers a column holds: another array when it was worked out anew.
fn values_of(c: &Column) -> usize {
    std::sync::Arc::as_ptr(&c.values.0).cast::<f32>() as usize
}

/// Find Stray Points on the cloud's menu and card: `pointcloud.spacing` beside the window, with a
/// card that shows how far it is and cancels it. Over as many neighbours as before.
pub(crate) fn find_strays(app: &mut SolveApp, cloud: ObjectId) {
    let mut request = crate::file_load::Request::new("", crate::file_load::Kind::CloudSpacing);
    request.options.insert("cloud".into(), json!(cloud));
    if let Some((_, neighbours)) = app.session.doc.point_clouds.iter().find(|c| c.id == cloud).and_then(PointCloud::spacing) {
        request.options.insert("neighbours".into(), json!(neighbours));
    }
    // An error is said in the status line, as for any file operation.
    let _ = crate::file_load::begin_request(app, request);
}

/// `pointcloud.spacing` gave `result`: the cloud's card offers the limit it suggests. Asked for by
/// the person (`open`), the card opens when it is closed.
pub(crate) fn spacing_found(app: &mut SolveApp, result: &Value, open: bool) {
    let Some(id) = ObjectId::from_json(&result["cloud"]) else { return };
    let Some(values) = app.session.doc.point_clouds.iter().find(|c| c.id == id).and_then(|c| c.spacing()).map(|(c, _)| values_of(c)) else {
        return;
    };
    let limit = result["suggested_limit_mm"].as_f64().zip(result["above_limit"].as_u64().and_then(|n| usize::try_from(n).ok()));
    if open && app.tree.cloud_panel.as_ref().is_none_or(|p| p.cloud != id) {
        app.tree.cloud_panel = Some(CloudPanel::new(app, id));
    }
    if let Some(panel) = app.tree.cloud_panel.as_mut().filter(|p| p.cloud == id) {
        panel.strays = Some(Strays { values, limit });
    }
}

/// `n` with a comma between its thousands, as the counts of points are said.
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let first = digits.len() % 3;
    let (head, rest) = digits.split_at(first);
    let rest = rest.as_bytes().chunks(3).map(String::from_utf8_lossy);
    (!head.is_empty()).then(|| head.into()).into_iter().chain(rest).collect::<Vec<_>>().join(",")
}

/// A limit that hides more than one point in this many may be hiding a part of the scan.
const COARSE: usize = 20;

/// What Find Stray Points found, and the button that hides the points above its limit: the filter
/// to add. Nothing once the spacing is filtered, or was worked out anew since.
fn strays_offer(ui: &mut egui::Ui, doc: &solidcraft_engine::doc::Document, c: &PointCloud, strays: Option<Strays>) -> Option<Filter> {
    let (spacing, _) = c.spacing()?;
    let strays = strays.filter(|s| s.values == values_of(spacing))?;
    if c.filters.iter().any(|f| f.property == spacing.name) {
        return None;
    }
    let (text, button, range) = match strays.limit {
        None => (tr!("ui.point_cloud_no_strays").to_string(), tr!("ui.point_cloud_spacing_filter"), spacing.span().map(|[_, hi]| [0.0, hi])?),
        Some((limit, above)) => {
            let (count, total) = (grouped(above), grouped(c.len()));
            let text = if above.saturating_mul(COARSE) > c.len() {
                tr!("ui.point_cloud_strays_coarse", count = &count, total = &total)
            } else {
                let limit = crate::length_input::model_drag(doc, limit, 0.01, 2);
                tr!("ui.point_cloud_strays_found", count = &count, total = &total, limit = &limit)
            };
            (text, tr!("ui.point_cloud_hide_strays"), [0.0, limit])
        }
    };
    ui_kit::text(ui, &text, ui_kit::Text::Note("point_cloud_strays"));
    // One filter more would be kept and not drawn: it would hide nothing.
    if c.filters.len() >= DRAWN_FILTERS {
        let text = tr!("ui.point_cloud_strays_full", count = &DRAWN_FILTERS.to_string());
        ui_kit::text(ui, &text, ui_kit::Text::Note("point_cloud_strays_full"));
        return None;
    }
    ui_kit::button(ui, button, ui_kit::Button::Normal).clicked().then(|| Filter { property: spacing.name.clone(), keep: Keep::Range { range } })
}

/// The ways the card colours the points, as the dropdown lists them.
const COLOR_BY: [(ColorBy, &str); 3] = [(ColorBy::File, "File Colors"), (ColorBy::Single, "Single Color"), (ColorBy::Height, "Height")];

/// The names of `property` when it is filtered by a set of values: a label whose values span
/// fewer than the 32 the view's mask holds. Any other property is filtered by a range.
fn label<'a>(c: &'a PointCloud, property: &str) -> Option<&'a Names> {
    let names = c.complex.names(property)?;
    let (lo, hi) = names.values.iter().fold((i32::MAX, i32::MIN), |(lo, hi), (v, _)| (lo.min(*v), hi.max(*v)));
    (i64::from(hi) - i64::from(lo) < 32).then_some(names)
}

/// Bins of a track's bars: about one a point across the card.
fn bins(ui: &egui::Ui) -> usize {
    (ui.available_width().round() as usize).clamp(16, 1024)
}

/// The filters as `pointcloud.edit` takes them.
fn filters_json(filters: &[Filter]) -> Vec<Value> {
    filters.iter().map(|f| serde_json::to_value(f).unwrap_or(Value::Null)).collect()
}

/// The filters with `value` of the label `property` shown or hidden: in its set filter, or in a
/// new one keeping every named value but it.
fn toggled(c: &PointCloud, names: &Names, value: i32) -> Vec<Value> {
    let mut filters = c.filters.clone();
    match filters.iter_mut().find(|f| f.property == names.property && matches!(f.keep, Keep::Values { .. })) {
        Some(Filter { keep: Keep::Values { values }, .. }) => {
            if let Some(k) = values.iter().position(|v| *v == value) {
                values.remove(k);
            } else {
                values.push(value);
            }
        }
        _ => filters.push(Filter {
            property: names.property.clone(),
            keep: Keep::Values { values: names.values.iter().map(|(v, _)| *v).filter(|v| *v != value).collect() },
        }),
    }
    filters_json(&filters)
}

/// A label's legend: a swatch and a name per value, dimmed when a filter hides it. The value
/// clicked, to show or hide.
fn legend(ui: &mut egui::Ui, c: &PointCloud, names: &Names) -> Option<i32> {
    let kept = c.filters.iter().find_map(|f| match &f.keep {
        Keep::Values { values } if f.property == names.property => Some(values.clone()),
        _ => None,
    });
    let mut clicked = None;
    for (v, name) in &names.values {
        let shown = kept.as_ref().is_none_or(|k| k.contains(v));
        let colour = crate::theme::model_color(label_color(f64::from(*v)));
        let swatch = if shown { colour } else { colour.gamma_multiply(0.16) };
        let response = ui
            .horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 3.0, swatch);
                let text = egui::RichText::new(name.as_str());
                ui.add(egui::Label::new(if shown { text } else { text.weak().strikethrough() }).sense(egui::Sense::click()))
            })
            .inner;
        if response.clicked() {
            clicked = Some(*v);
        }
    }
    clicked
}

pub(super) fn rows(app: &mut SolveApp, rows: &mut Rows<'_>, depth: usize, acts: &mut Actions) {
    let clouds: Vec<(ObjectId, String, bool)> = app.session.doc.point_clouds.iter().map(|c| (c.id, c.name.clone(), c.visible)).collect();
    if clouds.is_empty() {
        return;
    }
    let key = "point_clouds";
    // Like the other folders, it starts closed while the Browser's rows do (Preferences › Layout).
    let start_open = rows_start_open(app);
    let open = is_open(app, key, start_open);
    // The folder's eye is its own: each cloud keeps its eye while the folder hides them all.
    let shown = !app.session.folder_hidden(POINT_CLOUDS_FOLDER);
    let r = node_row(
        rows,
        Spec { key, ..Default::default() },
        Row { depth, fold: Some(open), eye: Some(shown), icon: "folder", label: "Point Clouds", dim: !shown, ..Default::default() },
    );
    if r.fold || r.clicked {
        toggle(app, key, start_open);
    }
    if r.eye {
        toggle_folder(app, POINT_CLOUDS_FOLDER);
    }
    if !open {
        return;
    }
    for (id, name, visible) in clouds {
        let cloud_key = format!("point_cloud:{id}");
        let r = node_row(
            rows,
            Spec { key: &cloud_key, ..Default::default() },
            Row { depth: depth + 1, eye: Some(visible), icon: "point", label: &name, name: true, dim: !visible || !shown, ..Default::default() },
        );
        if r.eye {
            let _ = app.run("pointcloud.edit", json!({ "cloud": id, "visible": !visible }));
        }
        if r.double {
            app.tree.cloud_panel = Some(CloudPanel::new(app, id));
        }
        if let Some(p) = r.secondary {
            acts.menu = Some((p, Target::PointCloud { id }));
        }
    }
}

/// The menu of a point cloud.
pub fn items(app: &SolveApp, id: ObjectId) -> Vec<Item> {
    let visible = app.session.doc.point_clouds.iter().find(|c| c.id == id).is_some_and(|c| c.visible);
    vec![
        Item::action("ui.editPointCloud", "Edit Point Cloud", "edit").with(json!({ "cloud": id })),
        Item::action("pointcloud.spacing", "Find Stray Points", "inspect").with(json!({ "cloud": id })),
        Item::action("scan.align", "Align Scan", "align").with(json!({ "cloud": id })),
        Item::sep(),
        Item::action("pointcloud.delete", "Delete", "delete").with(json!({ "cloud": id })),
        Item::sep(),
        Item::action("pointcloud.edit", "Show/Hide", "eye").key("V").with(json!({ "cloud": id, "visible": !visible })),
    ]
}

pub(crate) fn panel(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut m) = app.tree.cloud_panel.clone() else { return };
    let Some(c) = app.session.doc.point_clouds.iter().find(|c| c.id == m.cloud).cloned() else {
        app.tree.cloud_panel = None;
        return;
    };
    let mut edit: Option<Value> = None;
    let mut reload = false;
    let mut find = false;
    let title = tr!("browser.edit_point_cloud_title", name = &c.name);
    let auto = if c.color_by == ColorBy::Height { m.auto_range(&c) } else { None };
    let dots = m.dots(&c);
    let now = ctx.input(|i| i.time);
    // A playing filter moves on; at the end of its span it stops, and is written once.
    let mut stop_play = false;
    // A filter gone from under it (a reload, an agent's edit, an undo) ends the play, unwritten,
    // or its range would land on the filter that took its place.
    m.play.take_if(|p| c.filters.get(p.filter).is_none_or(|f| f.property != p.property));
    if let Some(p) = m.play.as_mut()
        && let Some(span) = c.filters.get(p.filter).and_then(|f| c.span(&f.property))
    {
        let integer = c.filters.get(p.filter).is_some_and(|f| c.complex.integer(&f.property));
        let [a, b] = range_track::loupe(ctx, &filter_key(c.id, p.filter), span);
        stop_play = p.step(now, (b - a) / PLAY_SECONDS, span, integer);
        ctx.request_repaint();
    }
    // The cloud as the view draws it now, a playing filter where it is: the filters the tracks
    // apply, how their bars are coloured, as the cloud is, and the values they snap to, where a
    // label changes.
    let live = crate::point_clouds::as_drawn(&c, |k| m.playing(c.id, k)).into_owned();
    let drawn: Vec<Filter> = live.filters.iter().take(DRAWN_FILTERS).cloned().collect();
    let paint = match (c.colored_property(), crate::point_clouds::color_range(ctx, &live)) {
        (Some(n), _) if c.complex.integer(n) => Paint::Palette { property: n.to_string() },
        (Some(n), Some(range)) => Paint::Ramp { property: n.to_string(), range },
        _ => Paint::One,
    };
    let changes_of = c.colored_property().filter(|n| c.complex.integer(n)).map(str::to_string);
    let (pivot, at) = crate::shell::floating_editor_anchor(app, ctx);
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_point_cloud_panel"), "point", &title)
        .placed(pivot, at)
        .fields()
        .actions("", tr!("ui.close"), None)
        .show(ctx, true, |ui| {
            ui_kit::row(ui, solidcraft_ui_text::tr_label("Points"), |ui| ui.label(c.len().to_string()));
            // The dots' size, where some points are dots: those no segment or triangle ends on.
            if dots > 0 {
                if dots < c.len() {
                    ui_kit::row(ui, solidcraft_ui_text::tr_label("Dots"), |ui| ui.label(dots.to_string()));
                }
                let mut size = c.point_size;
                if ui_kit::row(ui, tr!("ui.point_cloud_size"), |ui| ui_kit::slider(ui, &mut size, 0.5..=16.0, Default::default()))
                    .changed()
                {
                    edit = Some(json!({ "cloud": c.id, "point_size": size }));
                }
            }
            let units: Vec<&str> = UNITS.iter().map(|(u, _)| *u).collect();
            let was = units.iter().position(|u| *u == c.units).unwrap_or(0);
            let mut unit = was;
            // A dropdown's response doesn't report the pick: compare the index.
            ui_kit::row(ui, tr!("ui.point_cloud_units"), |ui| ui_kit::dropdown(ui, "point_cloud_units", &mut unit, &units));
            if unit != was
                && let Some(u) = units.get(unit)
            {
                edit = Some(json!({ "cloud": c.id, "units": u }));
            }
            // The file's up axis: Y turns a scan written with Y up to stand on the design's Z.
            let axes = [Up::Z, Up::Y];
            let labels = ["Z", "Y"];
            let was = axes.iter().position(|a| *a == c.up).unwrap_or(0);
            let mut axis = was;
            ui_kit::row(ui, tr!("ui.point_cloud_up"), |ui| ui_kit::dropdown(ui, "point_cloud_up", &mut axis, &labels));
            if axis != was
                && let Some(a) = axes.get(axis)
            {
                edit = Some(json!({ "cloud": c.id, "up": a.name() }));
            }
            // The ways of colouring, then every property of the file.
            let properties: Vec<&str> = c.property_names().filter(|n| !COORDINATES.contains(n)).collect();
            let labels: Vec<&str> = COLOR_BY.iter().map(|(_, l)| *l).chain(properties.iter().copied()).collect();
            let was = match c.color_by {
                ColorBy::Property => {
                    c.color_property.as_deref().and_then(|n| properties.iter().position(|p| *p == n)).map_or(0, |k| COLOR_BY.len() + k)
                }
                by => COLOR_BY.iter().position(|(b, _)| *b == by).unwrap_or(0),
            };
            let mut by = was;
            ui_kit::row(ui, tr!("ui.point_cloud_color_by"), |ui| ui_kit::dropdown(ui, "point_cloud_color_by", &mut by, &labels));
            if by != was {
                let name = COLOR_BY.get(by).map(|(b, _)| b.name()).or_else(|| properties.get(by - COLOR_BY.len()).copied());
                if let Some(name) = name {
                    edit = Some(json!({ "cloud": c.id, "color_by": name }));
                }
            }
            let colored = c.colored_property();
            let legend_shown = colored.and_then(|n| label(&c, n));
            match c.color_by {
                ColorBy::File if c.colors.is_empty() => {
                    ui_kit::row(ui, "", |ui| ui.weak(tr!("ui.point_cloud_no_file_colors")));
                }
                ColorBy::File => {}
                ColorBy::Single => {
                    let mut rgb = c.color.unwrap_or(PLAIN).map(byte);
                    if ui_kit::row(ui, solidcraft_ui_text::tr_label("Colour"), |ui| ui_kit::color_field(ui, &mut rgb)).changed() {
                        edit = Some(json!({ "cloud": c.id, "color": rgb.map(|v| f64::from(v) / 255.0) }));
                    }
                }
                ColorBy::Height | ColorBy::Property => {
                    let name = colored.unwrap_or_default();
                    if let Some(names) = legend_shown {
                        // A label: its legend, which also shows and hides its values.
                        if let Some(v) = legend(ui, &c, names) {
                            edit = Some(json!({ "cloud": c.id, "filters": toggled(&c, names, v) }));
                        }
                    } else if !c.complex.integer(name)
                        && let Some(span) = if c.color_by == ColorBy::Height { c.span("z").or(auto) } else { c.span(name) }
                    {
                        // A ramp over what is shown, unless its range is set.
                        let automatic = c.height_range.is_none();
                        if ui_kit::checkbox_row(ui, "point_cloud_auto_range", tr!("ui.point_cloud_auto_range"), automatic) {
                            edit = Some(json!({ "cloud": c.id, "color_range": if automatic { json!(crate::point_clouds::color_range(ui.ctx(), &live)) } else { Value::Null } }));
                        }
                        // The ramp's range is a range on a track of the property, over what the
                        // filters keep; a double click beside it gives it back to the filters.
                        let shown = crate::point_clouds::color_range(ui.ctx(), &live).unwrap_or(span);
                        let key = colour_key(c.id);
                        let ask = Ask {
                            property: name.to_string(),
                            span,
                            loupe: range_track::loupe(ui.ctx(), &key, span),
                            bins: bins(ui),
                            paint: Paint::Ramp { property: name.to_string(), range: shown },
                            filters: drawn.clone(),
                            changes_of: None,
                        };
                        let answer = m.tracks.answer(ui.ctx(), &c, &key, ask);
                        let out = range_track(
                            ui,
                            &Track {
                                key: &key,
                                range: shown,
                                span,
                                integer: false,
                                overview: answer.as_ref().map(|a| &a.overview),
                                loupe: answer.as_ref().map(|a| &a.loupe),
                                changes: &[],
                                // An automatic range moves with a playing filter: its moving end
                                // stays in the loupe.
                                follow: m.play.as_ref().filter(|_| automatic).map(|p| if p.part == Part::Low { shown[0] } else { shown[1] }),
                            },
                        );
                        if let Some(range) = out.range {
                            edit = Some(json!({ "cloud": c.id, "color_range": range }));
                        } else if out.whole {
                            edit = Some(json!({ "cloud": c.id, "color_range": Value::Null }));
                        }
                    }
                }
            }
            // Filters: only what every one of them keeps is shown.
            let mut filters = c.filters.clone();
            let mut changed = false;
            find = ui_kit::button(ui, tr!("ui.point_cloud_find_strays"), ui_kit::Button::Normal)
                .backing_on_hover_text(tr!("ui.point_cloud_find_strays_tip"))
                .clicked();
            if let Some(f) = strays_offer(ui, &app.session.doc, &c, m.strays) {
                filters.push(f);
                changed = true;
            }
            let mut removed = None;
            for (k, f) in c.filters.iter().enumerate() {
                let span = c.span(&f.property);
                let integer = c.complex.integer(&f.property);
                // Play or stop, by ▶ or Space on the track.
                let mut toggle = None;
                ui.horizontal(|ui| {
                    ui.label(crate::i18n::tr_dyn(&format!("Filter: {}", f.property)));
                    let playing = m.play.as_ref().is_some_and(|p| p.filter == k);
                    if let (Some(range), Some(span)) = (f.range(), span)
                        && ui_kit::button(
                            ui,
                            if playing {
                                format!("⏸ {}", solidcraft_ui_text::tr_label("Pause"))
                            } else {
                                format!("▶ {}", solidcraft_ui_text::tr_label("Play"))
                            },
                            ui_kit::Button::Small,
                        )
                        .clicked()
                    {
                        toggle = Some((m.playing(c.id, k).unwrap_or(range), span));
                    }
                    if ui_kit::button(ui, "×", ui_kit::Button::Small).clicked() {
                        removed = Some(k);
                    }
                });
                if k >= DRAWN_FILTERS {
                    ui.weak(crate::i18n::tr_dyn(&format!("Not drawn: the view applies {DRAWN_FILTERS} filters at most")));
                }
                match (&f.keep, span) {
                    (Keep::Values { .. }, _) => match label(&c, &f.property) {
                        Some(names) if legend_shown.is_some_and(|l| l.property == names.property) => {
                            ui.weak(solidcraft_ui_text::tr_label("Shown and hidden in the legend above"));
                        }
                        Some(names) => {
                            if let Some(v) = legend(ui, &c, names) {
                                edit = Some(json!({ "cloud": c.id, "filters": toggled(&c, names, v) }));
                            }
                        }
                        None => {}
                    },
                    (Keep::Range { range }, Some(span)) => {
                        let shown = m.playing(c.id, k).unwrap_or(*range);
                        let key = filter_key(c.id, k);
                        // The track shows what the other filters keep.
                        let others = drawn.iter().enumerate().filter(|(j, _)| *j != k).map(|(_, f)| f.clone()).collect();
                        let ask = Ask {
                            property: f.property.clone(),
                            span,
                            loupe: range_track::loupe(ui.ctx(), &key, span),
                            bins: bins(ui),
                            paint: paint.clone(),
                            filters: others,
                            changes_of: changes_of.clone(),
                        };
                        let answer = m.tracks.answer(ui.ctx(), &c, &key, ask);
                        let moving = m.play.as_ref().filter(|p| p.filter == k).map(|p| if p.part == Part::Low { shown[0] } else { shown[1] });
                        let out = range_track(
                            ui,
                            &Track {
                                key: &key,
                                range: shown,
                                span,
                                integer,
                                overview: answer.as_ref().map(|a| &a.overview),
                                loupe: answer.as_ref().map(|a| &a.loupe),
                                changes: answer.as_ref().map_or(&[][..], |a| &a.changes[..]),
                                follow: moving,
                            },
                        );
                        let moved = out.range.or(out.whole.then_some(span));
                        if let Some(range) = moved
                            && let Some(slot) = filters.get_mut(k)
                        {
                            slot.keep = Keep::Range { range };
                            changed = true;
                            // Moving it by hand stops it playing.
                            if m.play.as_ref().is_some_and(|p| p.filter == k) {
                                m.play = None;
                            }
                        }
                        if out.play {
                            toggle = Some((moved.unwrap_or(shown), span));
                        }
                    }
                    (Keep::Range { .. }, None) => {}
                }
                if let Some((range, span)) = toggle {
                    if m.play.as_ref().is_some_and(|p| p.filter == k) {
                        stop_play = true;
                    } else {
                        // Another filter playing stops where it is.
                        if let Some(p) = m.play.take()
                            && let Some(slot) = filters.get_mut(p.filter)
                        {
                            slot.keep = Keep::Range { range: p.now };
                            changed = true;
                        }
                        let part = range_track::last_part(ui.ctx(), &filter_key(c.id, k));
                        m.play = Some(Play::new(k, f.property.clone(), part, range, span, now));
                    }
                }
            }
            if !drawn.is_empty()
                && let Some([hidden, total]) =
                    m.tracks.answer(ui.ctx(), &c, &format!("point_cloud_{}_shown", c.id), Ask::count(drawn.clone())).and_then(|a| a.hidden)
            {
                let text = tr!("ui.point_cloud_hidden", count = &grouped(hidden), total = &grouped(total));
                ui_kit::text(ui, &text, ui_kit::Text::Note("point_cloud_hidden"));
            }
            if let Some(k) = removed {
                filters.remove(k);
                changed = true;
                m.play = None;
            }
            let all: Vec<&str> = c.property_names().collect();
            if c.filters.len() < MAX_FILTERS {
                let mut add_labels = vec![solidcraft_ui_text::tr_label("Add filter…")];
                add_labels.extend(all.iter().copied());
                let mut pick = 0;
                ui_kit::row(ui, solidcraft_ui_text::tr_label("Filter by"), |ui| ui_kit::dropdown(ui, "point_cloud_add_filter", &mut pick, &add_labels));
                if let Some(name) = all.get(pick.wrapping_sub(1)) {
                    // A label keeps all its values at first, anything else its whole span.
                    let keep = match (label(&c, name), c.span(name)) {
                        (Some(names), _) => Some(Keep::Values { values: names.values.iter().map(|(v, _)| *v).collect() }),
                        (None, Some(span)) => Some(Keep::Range { range: span }),
                        (None, None) => None,
                    };
                    if let Some(keep) = keep {
                        filters.push(Filter { property: name.to_string(), keep });
                        changed = true;
                    }
                }
            }
            if changed {
                edit = Some(json!({ "cloud": c.id, "filters": filters_json(&filters) }));
            }
            if !c.source.is_empty() && ui_kit::button(ui, tr!("ui.point_cloud_reload"), ui_kit::Button::Normal).clicked() {
                reload = true;
            }
        });
    // A filter that stops playing is written where it stopped.
    if stop_play && let Some(p) = m.play.take() {
        let mut filters = c.filters.clone();
        if let Some(f) = filters.get_mut(p.filter) {
            f.keep = Keep::Range { range: p.now };
            // Joined to a change made on the same frame, so neither is lost.
            let mut e = edit.take().unwrap_or_else(|| json!({ "cloud": c.id }));
            if let Some(o) = e.as_object_mut() {
                o.insert("filters".into(), json!(filters_json(&filters)));
            }
            edit = Some(e);
        }
    }
    if reload {
        crate::network_prompt::reload_cloud(app, c.id, &c.source);
    }
    if let Some(p) = edit {
        m.start.follow_undo(&app.session.undo);
        if app.run("pointcloud.edit", p).is_ok() {
            // One undo step for the whole edit.
            m.start.fold(&mut app.session.undo);
        }
    }
    app.tree.cloud_panel = if closed || action == ui_kit::Action::Cancel { None } else { Some(m) };
    // Once the card is back in its place: the browser build works it out here, and tells the card.
    if find {
        find_strays(app, c.id);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn a_cloud_has_a_menu_and_a_card_that_closes() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let dir = std::env::temp_dir().join(format!("solidcraft-browser-cloud-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("scan.xyz");
        std::fs::write(
            &path,
            "0 0 0 255 0 0
1 0 0 0 255 0
",
        )
        .unwrap();
        let id = super::ObjectId::from_json(&h.app.run("pointcloud.insert", json!({"path": path.to_string_lossy()})).unwrap()["cloud"]).unwrap();
        let items = super::items(&h.app, id);
        assert!(items.iter().any(|i| i.id == "pointcloud.delete"));
        h.app.tree.cloud_panel = Some(super::CloudPanel::new(&h.app, id));
        h.frames(4);
        assert!(h.widget("Close").is_some());
        // Each way of colouring shows its own rows.
        for by in ["single", "height", "file"] {
            h.app.run("pointcloud.edit", json!({"cloud": id, "color_by": by})).unwrap();
            h.frames(2);
        }
        h.app.run("pointcloud.edit", json!({"cloud": id, "color_by": "height"})).unwrap();
        h.frames(2);
        assert!(h.widget(solidcraft_ui_text::tr_by_id("ui.point_cloud_auto_range")).is_some());
        h.step(&json!({"widget": "Close"})).unwrap();
        h.frames(2);
        assert!(h.app.tree.cloud_panel.is_none());
        assert_eq!(h.app.session.doc.point_clouds.len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The card names its cloud by a number every design reuses, so it stays with its design: the
    /// design switched to shows no card, and keeps its own undo history.
    #[test]
    fn a_tab_switch_keeps_the_card_with_its_design() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let dir = std::env::temp_dir().join(format!("solidcraft-browser-cloud-tabs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = layered_segments(&dir);
        let insert = |h: &mut crate::scenario::Harness| {
            let id = super::ObjectId::from_json(&h.app.run("pointcloud.insert", json!({"path": path.to_string_lossy()})).unwrap()["cloud"]).unwrap();
            h.app.run("pointcloud.edit", json!({"cloud": id, "color_by": "height", "filters": [{"property": "t", "range": [2.0, 5.0]}]})).unwrap();
            id
        };
        let first = insert(&mut h);
        // As a design just opened from a file: nothing to undo.
        h.app.session.undo.clear();
        h.app.run("file.new", json!({"new_tab": true})).unwrap();
        let second = insert(&mut h);
        assert_eq!(second, first, "both designs number their clouds alike");
        let steps = h.app.session.undo.len();

        crate::documents::switch(&mut h.app, 0);
        let mut card = super::CloudPanel::new(&h.app, first);
        card.play = Some(super::Play::new(0, "t".into(), super::Part::High, [2.0, 5.0], [0.0, 10.0], 0.0));
        h.app.tree.cloud_panel = Some(card);
        h.frames(4);
        let [x, y] = h.widget(solidcraft_ui_text::tr_by_id("ui.point_cloud_auto_range")).expect("the card is shown");

        crate::documents::switch(&mut h.app, 1);
        h.frames(4);
        // A click where the card's checkbox was must not edit this design's cloud.
        h.call("ui.click", json!({"x": x, "y": y}));
        h.frames(2);
        assert_eq!(h.app.session.undo.len(), steps, "this design's undo history is as it was");
        assert!(h.app.session.doc.point_clouds[0].height_range.is_none());
        assert!(h.app.tree.cloud_panel.is_none(), "the other design's card is not shown here");

        crate::documents::switch(&mut h.app, 0);
        h.frames(2);
        let card = h.app.tree.cloud_panel.as_ref().expect("the card comes back with its design");
        assert_eq!(card.cloud, first);
        assert!(card.play.is_none(), "a playing filter stopped with its tab");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A PLY file of ten segments along x, `t` running 0 to 10 along them and two segments to a
    /// layer: the layer changes at t = 2, 4, 6 and 8.
    fn layered_segments(dir: &std::path::Path) -> std::path::PathBuf {
        let mut ply = String::from(
            "ply\nformat ascii 1.0\nelement vertex 11\nproperty float x\nproperty float y\nproperty float z\nproperty float t\n\
             element edge 10\nproperty int vertex1\nproperty int vertex2\nproperty int layer\nend_header\n",
        );
        for i in 0..=10 {
            ply += &format!("{i} 0 0 {i}\n");
        }
        for i in 0..10 {
            ply += &format!("{i} {} {}\n", i + 1, i / 2);
        }
        let path = dir.join("layers.ply");
        std::fs::write(&path, ply).unwrap();
        path
    }

    /// A cloud of `points` in a design of its own, with its card open.
    fn card_of(name: &str, points: &str) -> (crate::scenario::Harness, super::ObjectId, std::path::PathBuf) {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let dir = std::env::temp_dir().join(format!("solidcraft-browser-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{name}.xyz"));
        std::fs::write(&path, points).unwrap();
        let id = super::ObjectId::from_json(&h.app.run("pointcloud.insert", json!({"path": path.to_string_lossy()})).unwrap()["cloud"]).unwrap();
        h.app.tree.cloud_panel = Some(super::CloudPanel::new(&h.app, id));
        h.frames(4);
        (h, id, dir)
    }

    /// #39298: the card finds the stray points, says how many before it hides any, offers the filter
    /// with its limit, counts what is hidden, and shows them again without the filter.
    #[test]
    fn the_card_finds_stray_points_and_hides_them_when_asked() {
        // A 1 mm grid of 60 × 60 points and six points far off it.
        let mut points: String = (0..3600).map(|i| format!("{} {} 0\n", i % 60, i / 60)).collect();
        points += "30 30 26\n-15 12 5\n80 10 8\n20 -22 4\n30 90 12\n10 5 -19\n";
        let (mut h, id, dir) = card_of("strays", &points);
        assert!(h.app.tree.cloud_panel.as_ref().unwrap().strays.is_none() && h.widget("Hide Stray Points").is_none());
        let steps = h.app.session.undo.len();
        h.step(&json!({"widget": "Find Stray Points"})).unwrap();
        h.frames(3);
        let c = h.app.session.doc.point_clouds[0].clone();
        assert_eq!((c.color_property.as_deref(), c.filters.len(), h.app.session.undo.len()), (Some("Spacing"), 0, steps + 1));
        let limit = h.app.tree.cloud_panel.as_ref().unwrap().strays.unwrap().limit.unwrap();
        assert_eq!(limit.1, 6);
        let said = crate::length_input::model_drag(&h.app.session.doc, limit.0, 0.01, 2);
        assert!(h.widget(&format!("6 of 3,606 points stand out: their spacing is over {said}.")).is_some());

        h.step(&json!({"widget": "Hide Stray Points"})).unwrap();
        // The count comes from the tracks' thread.
        let began = std::time::Instant::now();
        while h.widget("6 of 3,606 points hidden").is_none() {
            assert!(began.elapsed() < std::time::Duration::from_secs(120), "the card says how many points are hidden");
            h.frames(1);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let c = &h.app.session.doc.point_clouds[0];
        assert_eq!((c.filters[0].property.as_str(), c.filters[0].range()), ("Spacing", Some([0.0, limit.0])));
        assert!(h.widget("Hide Stray Points").is_none(), "they are hidden");
        assert_eq!(h.app.session.undo.len(), steps + 2, "finding them and hiding them are two undo steps");
        h.app.run("pointcloud.edit", json!({"cloud": id, "filters": null})).unwrap();
        h.frames(3);
        assert!(h.widget("6 of 3,606 points hidden").is_none() && h.widget("Hide Stray Points").is_some());
        // Worked out by an agent meanwhile, the card's offer is not of the numbers the cloud has now.
        h.app.run("pointcloud.spacing", json!({"cloud": id, "neighbours": 4})).unwrap();
        h.frames(3);
        assert!(h.widget("Hide Stray Points").is_none());
        // The cloud's menu does the same, and opens the card.
        h.app.tree.cloud_panel = None;
        let item = super::items(&h.app, id).into_iter().find(|i| i.id == "pointcloud.spacing").unwrap();
        assert_eq!(item.params, Some(json!({"cloud": id})));
        super::find_strays(&mut h.app, id);
        let began = std::time::Instant::now();
        while !h.app.file_load.idle() {
            assert!(began.elapsed() < std::time::Duration::from_secs(120));
            h.frames(1);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        h.frames(3);
        assert!(h.app.tree.cloud_panel.as_ref().is_some_and(|p| p.cloud == id && p.strays.is_some()));
        assert_eq!(h.app.session.doc.point_clouds[0].spacing().map(|(_, n)| n), Some(4), "over as many neighbours as before");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_card_asks_about_a_coarse_area_and_leaves_the_limit_to_the_user_without_strays() {
        // Half of the area 4 times coarser: 500 of 8,285 points.
        let mut half: String = (0..173 * 45).map(|i| format!("{} {} 0\n", i % 173, i / 173)).collect();
        half.extend((0..500).map(|i| format!("{} {} 0\n", i % 25 * 4, 48 + i / 25 * 4)));
        let (mut h, _, dir) = card_of("coarse", &half);
        h.step(&json!({"widget": "Find Stray Points"})).unwrap();
        h.frames(3);
        assert!(h.widget("500 of 8,285 points would be hidden. Is one area scanned more coarsely?").is_some());
        assert!(h.app.session.doc.point_clouds[0].filters.is_empty(), "it says so before anything is hidden");
        let _ = std::fs::remove_dir_all(dir);

        let grid: String = (0..900).map(|i| format!("{} {} 0\n", i % 30, i / 30)).collect();
        let (mut h, _, dir) = card_of("grid", &grid);
        h.step(&json!({"widget": "Find Stray Points"})).unwrap();
        h.frames(3);
        assert!(h.widget("Nothing stands out. Set the limit yourself.").is_some() && h.widget("Hide Stray Points").is_none());
        h.step(&json!({"widget": "Filter by Spacing"})).unwrap();
        h.frames(2);
        let c = &h.app.session.doc.point_clouds[0];
        assert_eq!((c.filters.len(), c.shown_count(&c.filters)), (1, 900), "a filter that keeps every point, to set by hand");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A file read again can leave the filters, and so what the card asks, as they were: the count
    /// is of the points there are now.
    #[test]
    fn the_count_of_hidden_points_follows_a_reload() {
        let (mut h, id, dir) = card_of("reload-count", "0 0 0\n5 0 0\n20 0 0\n");
        h.app.run("pointcloud.edit", json!({"cloud": id, "filters": [{"property": "x", "range": [0, 10]}]})).unwrap();
        let until = |h: &mut crate::scenario::Harness, text: &str| {
            let began = std::time::Instant::now();
            while h.widget(text).is_none() {
                assert!(began.elapsed() < std::time::Duration::from_secs(60), "the card says: {text}");
                h.frames(1);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        };
        until(&mut h, "1 of 3 points hidden");
        std::fs::write(dir.join("reload-count.xyz"), "0 0 0\n20 0 0\n21 0 0\n22 0 0\n").unwrap();
        h.app.run("pointcloud.reload", json!({"cloud": id})).unwrap();
        until(&mut h, "3 of 4 points hidden");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The view draws with the first four filters: a fifth would be kept and hide nothing, so the
    /// card says to remove one in place of offering it.
    #[test]
    fn stray_points_are_not_offered_a_filter_the_view_does_not_draw() {
        let grid: String = (0..400).map(|i| format!("{} {} 0\n", i % 20, i / 20)).collect();
        let (mut h, id, dir) = card_of("strays-full", &(grid + "10 10 40\n"));
        let wide = |p: &str| json!({"property": p, "range": [-100, 100]});
        let full = "The view applies at most 4 filters. Remove one to filter by Spacing.";
        for (filters, offered) in [(vec![wide("x"), wide("y"), wide("z"), wide("x")], false), (vec![wide("x"), wide("y"), wide("z")], true)] {
            h.app.run("pointcloud.edit", json!({"cloud": id, "filters": filters})).unwrap();
            h.step(&json!({"widget": "Find Stray Points"})).unwrap();
            h.frames(3);
            assert_eq!(h.app.tree.cloud_panel.as_ref().unwrap().strays.unwrap().limit.map(|(_, above)| above), Some(1));
            assert_eq!((h.widget("Hide Stray Points").is_some(), h.widget(full).is_some()), (offered, !offered));
        }
        h.step(&json!({"widget": "Hide Stray Points"})).unwrap();
        let c = &h.app.session.doc.point_clouds[0];
        assert_eq!((c.filters.len(), c.shown_count(&c.filters)), (4, 400), "the view draws the filter it offered");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn counts_are_said_with_their_thousands_apart() {
        let said = [0, 7, 999, 1000, 3208, 123_456, 20_000_000].map(super::grouped);
        assert_eq!(said, ["0", "7", "999", "1,000", "3,208", "123,456", "20,000,000"]);
    }

    /// Filters are told by place: one gone from under a play moves the next into its place, which
    /// must not take the play's range, on screen or written when the play ends.
    #[test]
    fn a_filter_gone_from_under_a_play_ends_the_play() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let dir = std::env::temp_dir().join(format!("solidcraft-browser-play-gone-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = layered_segments(&dir);
        let id = super::ObjectId::from_json(&h.app.run("pointcloud.insert", json!({"path": path.to_string_lossy()})).unwrap()["cloud"]).unwrap();
        let layer = json!({"property": "layer", "range": [0.0, 2.0]});
        h.app.run("pointcloud.edit", json!({"cloud": id, "filters": [{"property": "t", "range": [2.0, 5.0]}, layer]})).unwrap();
        let mut card = super::CloudPanel::new(&h.app, id);
        card.play = Some(super::Play::new(0, "t".into(), super::Part::High, [2.0, 5.0], [0.0, 10.0], 0.0));
        h.app.tree.cloud_panel = Some(card);
        h.frames(2);
        assert!(h.app.tree.cloud_panel.as_ref().unwrap().play.is_some(), "it plays while its filter is there");

        h.app.run("pointcloud.edit", json!({"cloud": id, "filters": [layer]})).unwrap();
        h.frames(2);
        let card = h.app.tree.cloud_panel.as_ref().unwrap();
        assert!(card.play.is_none() && card.playing(id, 0).is_none(), "the layer filter took its place");
        assert_eq!(h.app.session.doc.point_clouds[0].filters[0].range(), Some([0.0, 2.0]));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// #37132: a drag on a filter's track is one undo step, also once the undo history is full and
    /// no longer grows.
    #[test]
    fn a_drag_on_a_filter_track_is_one_undo_step_with_any_history() {
        for full in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            let dir = std::env::temp_dir().join(format!("solidcraft-browser-track-undo-{full}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = layered_segments(&dir);
            let id = super::ObjectId::from_json(&h.app.run("pointcloud.insert", json!({"path": path.to_string_lossy()})).unwrap()["cloud"]).unwrap();
            h.app.run("pointcloud.edit", json!({"cloud": id, "filters": [{"property": "t", "range": [2.0, 5.0]}]})).unwrap();
            if full {
                h.fill_undo_history();
            }
            h.app.tree.cloud_panel = Some(super::CloudPanel::new(&h.app, id));
            let key = super::filter_key(id, 0);
            let mut bars = None;
            for _ in 0..200 {
                h.frames(1);
                bars = crate::scenario::rect_of(&format!("range_track:{key}:bars"));
                if bars.is_some() && h.app.tree.cloud_panel.as_ref().is_some_and(|m| m.tracks.answered(&key)) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            h.frames(2);
            let r = bars.expect("the track is drawn");
            let range = |h: &crate::scenario::Harness| h.app.session.doc.point_clouds[0].filters[0].range().unwrap();
            let x = |t: f64| f64::from(r.left()) + t / 10.0 * f64::from(r.width());
            let y = f64::from(r.center().y);
            let last = h.app.session.undo.last().unwrap().doc.clone();
            h.call("ui.drag", json!({"x0": x(5.0), "y0": y, "x1": x(8.5), "y1": y, "steps": 8}));
            h.frames(2);
            assert!((range(&h)[1] - 8.5).abs() < 0.1, "full {full}: the end was dragged: {:?}", range(&h));
            h.app.run("edit.undo", json!({})).unwrap();
            assert_eq!(range(&h), [2.0, 5.0], "full {full}: one undo takes back the whole drag");
            let under = &h.app.session.undo.last().unwrap().doc;
            assert!(std::sync::Arc::ptr_eq(under, &last), "full {full}: the step under the drag is the one made before it");
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn a_filter_track_draws_snaps_steps_frames_and_plays() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let dir = std::env::temp_dir().join(format!("solidcraft-browser-track-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = layered_segments(&dir);
        let id = super::ObjectId::from_json(&h.app.run("pointcloud.insert", json!({"path": path.to_string_lossy()})).unwrap()["cloud"]).unwrap();
        h.app.run("pointcloud.edit", json!({"cloud": id, "color_by": "layer", "filters": [{"property": "t", "range": [2.0, 5.0]}]})).unwrap();
        h.app.tree.cloud_panel = Some(super::CloudPanel::new(&h.app, id));
        let key = super::filter_key(id, 0);
        let range = |h: &crate::scenario::Harness| h.app.session.doc.point_clouds[0].filters[0].range().unwrap();
        // The bars come from the worker: wait for them, and for the layer changes to snap to.
        let mut bars = None;
        for _ in 0..200 {
            h.frames(1);
            bars = crate::scenario::rect_of(&format!("range_track:{key}:bars"));
            if bars.is_some() && h.app.tree.cloud_panel.as_ref().is_some_and(|m| m.tracks.answered(&key)) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        h.frames(2);
        let r = bars.expect("the track is drawn");
        let x = |t: f64| f64::from(r.left()) + t / 10.0 * f64::from(r.width());
        let y = f64::from(r.center().y);
        let drag = |h: &mut crate::scenario::Harness, a: f64, b: f64| {
            h.call("ui.drag", json!({"x0": x(a), "y0": y, "x1": x(b), "y1": y, "steps": 8}));
            h.frames(2);
        };
        // Drawn beside the range: a new range, its start snapped to the layer change at 6.
        drag(&mut h, 6.04, 8.9);
        let [lo, hi] = range(&h);
        assert!(lo == 6.0 && (hi - 8.9).abs() < 0.05, "{lo} {hi}");
        // Its end dragged near 8 snaps to it; its start, far from any change, does not.
        drag(&mut h, 8.9, 7.97);
        drag(&mut h, 6.0, 6.5);
        let [lo, hi] = range(&h);
        assert!((lo - 6.5).abs() < 0.05 && hi == 8.0, "{lo} {hi}");
        // ← steps the start, touched last, to the change before it, then the one before that.
        for _ in 0..2 {
            h.call("ui.key", json!({"key": "ArrowLeft"}));
            h.frames(2);
        }
        assert_eq!(range(&h), [4.0, 8.0]);
        // A double click on the range frames the loupe on it; beside it, the whole span.
        h.call("ui.click", json!({"x": x(6.0), "y": y, "double": true}));
        h.frames(2);
        let [a, b] = super::range_track::loupe(&h.ctx, &key, [0.0, 10.0]);
        assert!(a > 3.0 && a < 4.0 && b > 8.0 && b < 9.0, "{a} {b}");
        // A double click on the strip above shows the whole span again; beside the range, the
        // range becomes the whole span.
        // (Past the double click's time, so that it is not a third click.)
        h.frames(30);
        let strip = crate::scenario::rect_of(&format!("range_track:{key}:strip")).unwrap();
        h.call("ui.click", json!({"x": f64::from(strip.center().x), "y": f64::from(strip.center().y), "double": true}));
        h.frames(2);
        assert_eq!(super::range_track::loupe(&h.ctx, &key, [0.0, 10.0]), [0.0, 10.0]);
        h.frames(30);
        h.call("ui.click", json!({"x": x(9.5), "y": y, "double": true}));
        h.frames(2);
        assert_eq!(range(&h), [0.0, 10.0]);
        // Space plays the part touched last (here the end, unrolling), written once when it stops.
        drag(&mut h, 10.0, 7.0);
        assert!((range(&h)[1] - 7.0).abs() < 0.05);
        h.call("ui.key", json!({"key": "Space"}));
        h.frames(2);
        assert!(h.app.tree.cloud_panel.as_ref().unwrap().play.is_some());
        h.frames(20);
        h.call("ui.key", json!({"key": "Space"}));
        h.frames(2);
        assert!(h.app.tree.cloud_panel.as_ref().unwrap().play.is_none());
        let [lo, hi] = range(&h);
        assert!(lo == 0.0 && hi > 7.0 && hi < 10.0, "played on from 7: {hi}");
        let _ = std::fs::remove_dir_all(dir);
    }
}
