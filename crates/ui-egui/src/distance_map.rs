//! Compare Bodies' colours in the window (#40207): the first body coloured by its distance to the
//! second, its key with the range to type, and a label at the largest distance on each side. The
//! distances are measured beside the window: [`tick`] starts a worker
//! ([`solidcraft_engine::Session::start_distance_job`]) while the map on has no measurement yet,
//! an operations row whose X, like Esc, stops it until the bodies are compared again. The numbers
//! shown are those the command replies with; the triangles carry colours alone.

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::schema::compare_map::LargestDistance;
use solidcraft_engine::status_items::StatusSetting;
use solidcraft_theme::Tokens;
use solidcraft_ui_text::tr_by_id;

use crate::SolveApp;
use crate::operations::Outcome;
use crate::ui_kit::{DetailSetting, DetailValue, Details};
use crate::viewport::{AnalysisLegend, Proj};

pub(crate) const COMMAND: &str = "inspect.compare";

/// A map measuring on a worker.
pub struct Measuring {
    pub(crate) job: solidcraft_engine::DistanceJob,
    /// Names the operations-panel row, so a later measuring is not taken for this one.
    pub(crate) serial: u64,
    /// The session it measures for: one in another tab is not this one's.
    session: u64,
}

impl Measuring {
    /// Whether the view still shows the map it measures: another tab, another map or none wants it
    /// no more.
    fn wanted(&self, app: &SolveApp) -> bool {
        self.session == app.session.uid && app.session.distances_asked() == Some(&*self.job.asked)
    }
}

/// The operations-panel row's key for `m`.
pub(crate) fn key(m: &Measuring) -> String {
    format!("compare_map:{}", m.serial)
}

/// Start the measuring a map wants, take up a finished one, and keep the window drawing while one
/// runs.
pub fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    if let Some(m) = &app.distances_measuring {
        let wanted = m.wanted(app);
        if m.job.finished() || !wanted {
            let Some(m) = app.distances_measuring.take() else { return };
            if !wanted {
                m.job.cancel();
            }
            let outcome = if m.job.progress.is_cancelled() { Outcome::Cancelled } else { Outcome::Done };
            crate::operations::ended(app, &key(&m), outcome);
            if let Some(why) = app.session.distances_failed() {
                app.set_status(why, true);
            }
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
    }
    if let Some(job) = app.session.start_distance_job() {
        app.distances_measuring = Some(Measuring { job, serial: crate::operations::serial(), session: app.session.uid });
    }
    // Its own worker's, or that of another run on the same bodies, which nothing else tells of.
    if matches!(standing(app), Some(Standing::Measuring)) {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

/// How the map on stands.
enum Standing {
    Measuring,
    Measured(std::sync::Arc<solidcraft_engine::ShownDistances>),
    /// Stopped by hand, until the bodies are compared again.
    Stopped,
    /// Why it has no colours.
    Failed(String),
}

/// How the map on stands; `None` while none is on.
fn standing(app: &SolveApp) -> Option<Standing> {
    let s = &app.session;
    s.distances_asked()?;
    Some(if let Some(kept) = s.distances_kept() {
        Standing::Measured(kept)
    } else if let Some(why) = s.distances_failed() {
        Standing::Failed(why)
    } else if s.distances_stopped() {
        Standing::Stopped
    } else {
        Standing::Measuring
    })
}

/// Stop a running measuring (Esc, or its row's X): the map stays without colours until it is asked
/// for again. `false` when none is running.
pub fn cancel(app: &mut SolveApp) -> bool {
    let Some(m) = app.distances_measuring.as_ref().filter(|m| !m.job.progress.is_cancelled() && !m.job.finished()) else { return false };
    m.job.cancel();
    if m.wanted(app) {
        app.session.stop_distances();
    }
    true
}

/// Compare Bodies started by hand: the map of the two bodies selected, without the regions, which
/// only a command's reply says.
pub(crate) fn start(app: &mut SolveApp) -> Result<Value, String> {
    app.run(COMMAND, json!({"map": {"only": true}}))
}

/// The distance `mm` with its side, as the view labels it: "+0.31 mm", "−0.02 mm"; zero as it is.
fn signed(app: &SolveApp, mm: f64) -> String {
    let size = crate::prefs::show_mm(app, mm.abs(), 1);
    if size == crate::prefs::show_mm(app, 0.0, 1) {
        size
    } else if mm > 0.0 {
        format!("+{size}")
    } else {
        format!("\u{2212}{size}")
    }
}

/// The key's rows, from the plus end down, then the grey of what is not compared: the shader runs
/// from the curvature ramp's flat end at the range's low end to its tight end at the high one.
pub(crate) fn legend(app: &SolveApp) -> Option<AnalysisLegend> {
    app.session.distances_asked()?;
    let title = solidcraft_ui_text::tr_command(COMMAND, "Compare Bodies");
    let t = Tokens::get();
    let col = solidcraft_theme::srgb;
    let ramp = t.analysis.curvature;
    let mut rows = Vec::new();
    if let Some([low, high]) = app.session.distance_range() {
        rows.push((col(ramp[2]), signed(app, high), false));
        rows.push((col(ramp[1]), signed(app, 0.5 * (low + high)), false));
        rows.push((col(ramp[0]), signed(app, low), false));
    }
    if app.session.distances_kept().is_some_and(|m| !m.measured.not_compared.faces.is_empty()) {
        rows.push((t.body, tr!("ui.compare_map_not_compared").to_owned(), true));
    }
    Some((title, None, rows))
}

/// The range as the status row says it, or that the map was stopped; while the range is fitted to
/// a measuring under way, that.
pub(crate) fn setting(app: &SolveApp, range: Option<[f64; 2]>) -> String {
    match (standing(app), range) {
        (Some(Standing::Stopped), _) => tr!("ui.compare_map_stopped").to_owned(),
        (_, Some([low, high])) => format!("{} … {}", signed(app, low), signed(app, high)),
        (Some(Standing::Failed(_)), None) => tr!("ui.compare_map_not_compared").to_owned(),
        (_, None) => tr!("ui.compare_map_measuring").to_owned(),
    }
}

/// The details card of the map on: the range and the limit to edit, and what was measured.
pub(crate) fn describe(app: &SolveApp, setting: &StatusSetting, details: &mut Details) {
    let StatusSetting::Distance { body, to, range_mm, fitted, within_mm, .. } = setting else { return };
    let length = |v: f64| DetailValue::Length { value: v, units: app.session.doc.units.clone(), decimals: app.preferences.length_decimals };
    let field = |id: &str, label: &str, value: DetailValue| DetailSetting {
        id: id.into(),
        label: tr_by_id(label).to_owned(),
        value,
        enabled: true,
        stacked: false,
    };
    let standing = standing(app);
    details.caption = Some(match &standing {
        Some(Standing::Measured(_)) => msg!("ui.compare_map_caption", body = body, to = to).tr().to_string(),
        Some(Standing::Failed(why)) => why.clone(),
        Some(Standing::Stopped) => tr!("ui.compare_map_stopped").to_owned(),
        Some(Standing::Measuring) | None => tr!("ui.compare_map_measuring").to_owned(),
    });
    if let Some([low, high]) = *range_mm {
        details.settings.push(field("high", "ui.compare_map_high", length(high)));
        details.settings.push(field("low", "ui.compare_map_low", length(low)));
    }
    // Off keeps the range as it is fitted now: there is none to keep before the first measurement.
    details.settings.push(DetailSetting { enabled: range_mm.is_some(), ..field("fit", "ui.compare_map_fit", DetailValue::Check(*fitted)) });
    details.settings.push(field("limit", "ui.compare_map_limit", DetailValue::Check(within_mm.is_some())));
    if let Some(within) = *within_mm {
        details.settings.push(field("within", "ui.compare_map_within", length(within)));
    }
    let Some(Standing::Measured(kept)) = standing else { return };
    let m = &kept.measured;
    let largest = |d: &Option<LargestDistance>| d.as_ref().map(|d| d.distance_mm);
    let rows = [
        (tr!("ui.compare_map_largest_plus"), largest(&m.largest_positive)),
        (tr!("ui.compare_map_largest_minus"), largest(&m.largest_negative)),
        (tr!("ui.compare_map_mean"), m.mean_mm),
    ];
    details.readout = rows.into_iter().filter_map(|(label, mm)| Some((label.to_owned(), signed(app, mm?)))).collect();
}

/// The command that shows the map of `setting` with field `id` set to `value`, everything else as
/// it is.
pub(crate) fn edit_params(setting: &StatusSetting, id: &str, value: &DetailValue) -> Option<Value> {
    let StatusSetting::Distance { body, to, range_mm, fitted, within_mm, tolerance_mm, spacing_mm } = setting else { return None };
    let number = match value {
        DetailValue::Length { value, .. } => Some(*value),
        _ => None,
    };
    let check = match value {
        DetailValue::Check(on) => Some(*on),
        _ => None,
    };
    let shown = range_mm.filter(|_| !fitted);
    let range = match id {
        "low" => Some([number?, (*range_mm)?[1]]),
        "high" => Some([(*range_mm)?[0], number?]),
        // Off keeps the range as it is fitted now, to edit.
        "fit" => Some((*range_mm)?).filter(|_| check == Some(false)),
        _ => shown,
    };
    let within = match id {
        "within" => Some(number?),
        // On starts at the far end of the colours: nothing they show is lost.
        "limit" => check?.then(|| range_mm.map_or(1.0, |[low, high]| low.abs().max(high.abs()))),
        _ => *within_mm,
    };
    let mut map = json!({"only": true});
    if let Some(range) = range {
        map["range_mm"] = json!(range);
    }
    if let Some(within) = within {
        map["within_mm"] = json!(within);
    }
    Some(json!({"a": body, "b": to, "tolerance": tolerance_mm, "spacing": spacing_mm, "map": map}))
}

/// A ring and a label at the largest distance on each side, over the model.
pub(crate) fn paint(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    let Some(asked) = app.session.distances_asked() else { return };
    if !app.body_drawn(&asked.a) {
        return;
    }
    let Some(shown) = app.session.distances_kept() else { return };
    let t = Tokens::get();
    let mark = |id: &str, d: &LargestDistance| {
        let Some(at) = proj.to_screen(Vec3::from(d.at)) else { return };
        let galley = painter.layout_no_wrap(signed(app, d.distance_mm), egui::FontId::proportional(t.font_body), t.text);
        let pad = egui::vec2(t.space_4, t.space_4);
        let rect = egui::Rect::from_min_size(at + egui::vec2(t.space_12, -t.space_12 - galley.size().y) - pad, galley.size() + 2.0 * pad);
        painter.line_segment([at, rect.left_bottom()], egui::Stroke::new(1.0, t.accent));
        painter.circle_filled(at, 3.0, t.accent);
        painter.circle_stroke(at, 6.0, egui::Stroke::new(1.5, t.accent));
        painter.rect_filled(rect, t.radius_sm, t.panel);
        painter.rect_stroke(rect, t.radius_sm, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
        painter.galley(rect.min + pad, galley, t.text);
        crate::scenario::publish_target(id, rect);
    };
    if let Some(d) = &shown.measured.largest_positive {
        mark("compare_map:largest_positive", d);
    }
    if let Some(d) = &shown.measured.largest_negative {
        mark("compare_map:largest_negative", d);
    }
}

/// Draw frames until the map on is measured beside the window.
#[cfg(test)]
pub(crate) fn settle(h: &mut crate::scenario::Harness) {
    h.frames(1);
    while h.app.distances_measuring.is_some() {
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.frames(1);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::scenario::Harness;
    use crate::ui_kit::DetailValue as V;

    /// A block `Old` and `New`, 0.3 mm higher, both selected, `New` first.
    fn two_blocks() -> Harness {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Old"})).unwrap();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10.3, "operation": "new", "body_name": "New"})).unwrap();
        h.app.session.selection = ["New", "Old"].map(|name| solidcraft_engine::Sel::Body { name: name.into() }).to_vec();
        h
    }

    /// #40207: Compare Bodies started on two selected bodies returns at once and measures beside
    /// the window, an operation Esc can stop; then the first body is coloured, the second is not
    /// drawn over it though the Browser shows it, and the largest distance has its label. Turning
    /// the colours off draws both as before. None of it is an undo step.
    #[test]
    fn compare_bodies_colours_the_first_of_two_selected() {
        let mut h = two_blocks();
        let (doc, undo) = (h.app.session.doc.clone(), h.app.session.undo.len());
        h.app.start("inspect.compare");
        assert!(h.app.session.distances_asked().is_some_and(|m| m.a == "New" && m.b == "Old"));
        assert!(h.app.session.distances_kept().is_none(), "nothing is measured on the window's thread");
        assert!(h.app.body_drawn("Old"), "both are drawn until there are colours");
        h.frames(1);
        let m = h.app.distances_measuring.as_ref().expect("a worker measures");
        let row = crate::operations::current(&h.app).into_iter().find(|r| r.key == super::key(m)).expect("the measuring is an operation");
        assert!(row.cancellable());
        super::settle(&mut h);
        h.frames(1);
        let shown = h.app.session.distances_kept().expect("measured");
        let largest = shown.measured.largest_positive.as_ref().expect("a distance outside `Old`");
        assert!((largest.distance_mm - 0.3).abs() < 1e-6 && (largest.at[2] - 10.3).abs() < 1e-9, "{largest:?}");
        assert!(h.app.session.body_visible("Old") && !h.app.body_drawn("Old") && h.app.body_drawn("New"));
        assert!(crate::scenario::rect_of("compare_map:largest_positive").is_some(), "the largest distance is labelled");
        assert_eq!(super::signed(&h.app, largest.distance_mm), format!("+{}", crate::prefs::show_mm(&h.app, 0.3, 1)));
        assert_eq!(super::signed(&h.app, -0.3), format!("\u{2212}{}", crate::prefs::show_mm(&h.app, 0.3, 1)));
        h.app.run("inspect.compare", json!({"clear": true})).unwrap();
        h.frames(1);
        assert!(h.app.body_drawn("Old") && crate::scenario::rect_of("compare_map:largest_positive").is_none());
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc) && undo == h.app.session.undo.len());
    }

    /// The caption of the map's details card, and its status row's setting.
    fn says(h: &Harness) -> (String, String) {
        let effect = h.app.session.status_items().remove(0);
        let card = crate::viewport_details::description(&h.app, &effect);
        (card.caption.unwrap_or_default(), super::setting(&h.app, h.app.session.distance_range()))
    }

    /// Two Model views of a design each colour the bodies compared there, under the names they get
    /// while the other view is shown.
    #[test]
    fn two_views_colour_their_own_bodies() {
        use solidcraft_views::ViewKind;

        use crate::documents::{view_activate, view_open};
        let mut h = two_blocks();
        let first = h.app.docs.views.active().id;
        h.app.start("inspect.compare");
        super::settle(&mut h);
        let second = view_open(&mut h.app, ViewKind::Model, None, false);
        h.app.run("inspect.compare", json!({"a": "Old", "b": "New", "map": {"only": true}})).unwrap();
        super::settle(&mut h);
        h.app.run("body.rename", json!({"body": "Old", "name": "Block"})).unwrap();
        for (view, a, b) in [(first, "New", "Block"), (second, "Block", "New")] {
            assert!(view_activate(&mut h.app, view));
            super::settle(&mut h);
            assert!(h.app.session.distances_asked().is_some_and(|m| m.a == a && m.b == b), "{:?}", h.app.session.distances_asked());
            assert!(h.app.body_drawn(a) && !h.app.body_drawn(b), "{a} is coloured");
        }
    }

    /// The second body is left out only while the first is drawn: with that one hidden or at 0 %
    /// it is drawn, and picked under a pointer that has not moved.
    #[test]
    fn the_second_body_is_drawn_and_picked_while_the_first_is_not() {
        use crate::viewport::{Hit, pick_cached, projection};
        let mut h = two_blocks();
        h.app.set_origin_shown(false);
        h.call("ui.view", json!({"view": "top"}));
        h.call("ui.view", json!({"view": "fit"}));
        let at = h.at(&json!({"world": [20, 15, 10]})).unwrap();
        let pos = egui::pos2(at[0] as f32, at[1] as f32);
        let picked = |h: &mut Harness| {
            let proj = projection(&h.app, h.app.viewport.rect.unwrap());
            let hits = pick_cached(&mut h.app, &proj, pos);
            let body = |hit: &Hit| if let Hit::Face { body, .. } = hit { Some(body.clone()) } else { None };
            hits.iter().filter_map(body).collect::<std::collections::BTreeSet<_>>()
        };
        assert!(picked(&mut h).contains("Old"), "without colours it lies there to pick");
        h.app.run("inspect.compare", json!({"a": "New", "b": "Old", "map": {"only": true}})).unwrap();
        super::settle(&mut h);
        let first = |h: &mut Harness| (h.app.body_drawn("New"), h.app.body_drawn("Old"), picked(h).into_iter().collect::<Vec<_>>());
        assert_eq!(first(&mut h), (true, false, vec!["New".to_owned()]));
        for (hide, hidden, show, shown) in [
            ("browser.opacity", json!({"percent": 0, "bodies": ["New"]}), "browser.opacity", json!({"percent": 100, "bodies": ["New"]})),
            ("browser.visibility", json!({"items": ["New"], "visible": false}), "browser.visibility", json!({"items": ["New"], "visible": true})),
        ] {
            h.app.run(hide, hidden).unwrap();
            assert_eq!(first(&mut h), (false, true, vec!["Old".to_owned()]), "{hide}");
            h.app.run(show, shown).unwrap();
            assert_eq!(first(&mut h), (true, false, vec!["New".to_owned()]), "{hide} back");
        }
    }

    /// The range is fitted until one is typed, and each field of the card changes that field alone;
    /// a new range colours what is measured already.
    #[test]
    fn the_details_card_sets_the_range_and_the_limit() {
        let mut h = two_blocks();
        h.app.start("inspect.compare");
        // Nothing is measured yet: there is no range to keep.
        let effect = h.app.session.status_items().remove(0);
        let card = crate::viewport_details::description(&h.app, &effect);
        assert_eq!(card.settings.iter().map(|s| (s.id.as_str(), s.enabled)).collect::<Vec<_>>(), [("fit", false), ("limit", true)]);
        assert!(crate::viewport_details::edit_params(&h.app, &effect, "fit", &V::Check(false)).is_none());
        super::settle(&mut h);
        let effect = h.app.session.status_items().remove(0);
        let card = crate::viewport_details::description(&h.app, &effect);
        let ids = |card: &crate::ui_kit::Details| card.settings.iter().map(|s| s.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&card), ["high", "low", "fit", "limit"]);
        assert!(matches!(card.settings[0].value, V::Length { value, .. } if (value - 0.3).abs() < 1e-6));
        assert!(matches!(card.settings[1].value, V::Length { value, .. } if (value + 0.3).abs() < 1e-6));
        assert!(matches!(card.settings[2].value, V::Check(true)));
        assert_eq!((card.key.len(), card.readout.len()), (3, 2), "the colours' rows; the largest and the mean");
        let length = |value: f64| V::Length { value, units: "mm".into(), decimals: 3 };
        let edit = |h: &mut Harness, id: &str, value: &V| {
            let effect = h.app.session.status_items().remove(0);
            let params = crate::viewport_details::edit_params(&h.app, &effect, id, value).unwrap();
            h.app.run(&effect.command, params).unwrap()
        };
        let reply = edit(&mut h, "high", &length(0.1));
        assert!(reply["map"]["measured"].is_object() && reply["map"].get("measuring").is_none(), "nothing to measure again: {reply}");
        let range = |h: &Harness| h.app.session.distance_range().unwrap();
        assert!((range(&h)[0] + 0.3).abs() < 1e-6 && range(&h)[1] == 0.1);
        edit(&mut h, "low", &length(-0.1));
        assert_eq!(range(&h), [-0.1, 0.1]);
        assert!(h.app.session.start_distance_job().is_none());
        edit(&mut h, "limit", &V::Check(true));
        super::settle(&mut h);
        assert_eq!(h.app.session.distances_asked().unwrap().within, Some(0.1));
        let effect = h.app.session.status_items().remove(0);
        let card = crate::viewport_details::description(&h.app, &effect);
        assert_eq!(ids(&card), ["high", "low", "fit", "limit", "within"]);
        assert_eq!(card.key.len(), 4, "the top is further than 0.1 mm away: not compared");
        edit(&mut h, "limit", &V::Check(false));
        edit(&mut h, "fit", &V::Check(true));
        assert!((range(&h)[1] - 0.3).abs() < 1e-6);
    }

    /// Esc stops the measuring, and it is not started again until the bodies are compared again.
    /// One stopped because nobody looks at it is.
    #[test]
    fn escape_stops_the_measuring() {
        let mut h = two_blocks();
        let measure = |h: &mut Harness| {
            h.app.run("inspect.compare", json!({"map": {"only": true}, "spacing": 0.05})).unwrap();
            let ctx = h.ctx.clone();
            super::tick(&mut h.app, &ctx);
        };
        measure(&mut h);
        assert!(super::cancel(&mut h.app), "Esc's cancel stops it");
        // The card and the status row say so at once, and go on saying it.
        let stopped = tr!("ui.compare_map_stopped").to_owned();
        assert_eq!(says(&h), (stopped.clone(), stopped.clone()));
        super::settle(&mut h);
        h.frames(3);
        assert!(h.app.distances_measuring.is_none() && h.app.session.distances_kept().is_none());
        h.app.run("body.rename", json!({"body": "Old", "name": "Older"})).unwrap();
        h.app.run("solid.move", json!({"bodies": ["Older"], "translate": [0, 0, 0.1]})).unwrap();
        h.frames(3);
        assert!(h.app.distances_measuring.is_none(), "whatever changes meanwhile");
        assert_eq!(says(&h), (stopped.clone(), stopped));
        for _ in 0..2 {
            h.app.run("edit.undo", json!({})).unwrap();
        }
        // Asked for again before the worker has stopped: measured again.
        measure(&mut h);
        assert!(super::cancel(&mut h.app));
        h.app.run("inspect.compare", json!({"map": {"only": true}, "spacing": 0.05})).unwrap();
        assert_eq!(says(&h).0, tr!("ui.compare_map_measuring"));
        super::settle(&mut h);
        assert!(h.app.session.distances_kept().is_some());
        // Turned off, or in another tab, it stops too, and goes on once it shows again.
        h.app.run("inspect.compare", json!({"map": {"only": true}, "spacing": 0.06})).unwrap();
        let ctx = h.ctx.clone();
        super::tick(&mut h.app, &ctx);
        let shown = h.app.session.analysis.take();
        super::tick(&mut h.app, &ctx);
        assert!(h.app.distances_measuring.is_none(), "nobody looks at it");
        h.app.session.analysis = shown;
        for _ in 0..3000 {
            super::settle(&mut h);
            if h.app.session.distances_kept().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(h.app.session.distances_kept().is_some());
        h.app.start("inspect.compare");
        super::settle(&mut h);
        assert!(h.app.session.distances_kept().is_some());
    }
}
