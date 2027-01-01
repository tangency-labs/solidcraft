//! One open assembly route. Neither picking nor letting go writes to the design. The
//! commands for Apply run on the same starting design as the preview; only the complete
//! transaction, including any dependent Cable bodies, can enter the undo history.

use crate::SolveApp;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::doc::{
    FeatureKind,
    routes::{RouteAnchor, lengths_for_cut},
};
use solidcraft_engine::geom::Vec3Geom as _;
use solidcraft_engine::schema::route_check::MAX_ANCHORS;
use solidcraft_engine::{ComputedCommands, EngineError, Session, kernel::Stop};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    Point,
    Replace(usize),
    Guide,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MotionSource {
    Current,
    Joint(u64),
    Study(u64),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Anchor {
    pub path: Vec<u64>,
    pub label: String,
    // A missing point is a broken attachment, never an implicit pin at the origin.
    pub point: Option<Vec3>,
    pub direction: Option<[f64; 3]>,
    pub slides: bool,
    pub radius: Option<f64>,
    pub round: bool,
}

pub(crate) fn point(v: &Value) -> Option<Vec3> {
    let [x, y, z] = serde_json::from_value::<[f64; 3]>(v.clone()).ok()?;
    Some(Vec3::new(x, y, z))
}

fn xyz(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

impl Anchor {
    fn listed(a: &Value, saved: &RouteAnchor) -> Self {
        // A broken row has no placement. Its corner and hold still belong to the
        // anchor, but the old part's local direction is not a world direction.
        // Leave the direction control on with a zero vector: the command requires
        // a new axis (or explicitly switching it off) before the repair can land.
        let direction = serde_json::from_value(a["direction"].clone()).ok().or_else(|| saved.direction.map(|_| [0.0; 3]));
        Self {
            path: saved.occurrence.clone(),
            label: a["occurrence"].as_str().unwrap_or_default().to_owned(),
            point: point(&a["at"]),
            direction,
            slides: saved.slides,
            radius: saved.radius,
            round: saved.round,
        }
    }

    fn params(&self, flexible: bool, interior: bool) -> Value {
        let mut a = json!({"occurrence": self.path, "point": self.point.map(xyz)});
        if let Some(direction) = self.direction.filter(|d| flexible || *d != [0.0; 3]) {
            a["direction"] = json!(direction);
        }
        if let Some(radius) = self.radius {
            a["radius"] = json!(radius);
        }
        a["slides"] = json!(interior && self.slides);
        if !flexible {
            a["round"] = json!(interior && self.round);
        }
        a
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pull {
    pub span: usize,
    pub fraction: f64,
    pub point: Vec3,
}

impl Pull {
    fn params(self) -> Value {
        json!({"span":self.span, "fraction":self.fraction, "point":xyz(self.point)})
    }
}

/// The values needed to distinguish a real edit from redisplaying an installed route.
/// Passing the same anchors or cut length again would discard the accepted installation
/// and, for a cut length, redistribute material between clips.
#[derive(Clone, Debug, Default, PartialEq)]
struct Layout {
    anchors: Vec<Anchor>,
    flexible: bool,
    cut_length: f64,
    split: Option<Vec<f64>>,
}

impl Layout {
    fn same_cut(&self, length: f64) -> bool {
        // A typed decimal and the sum of the saved spans can differ by a few
        // round-off errors. Never round to the panel's display precision.
        (self.cut_length - length).abs() <= self.cut_length * f64::EPSILON * self.anchors.len() as f64
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Guide {
    #[default]
    Original,
    Removed,
    Edge(Vec3),
}

pub(crate) struct CableDraft {
    pub route: Option<u64>,
    pub name: String,
    pub od: Option<f64>,
    pub flexible: bool,
    pub cut_length: f64,
    pub min_bend_radius: Option<f64>,
    // Span and pick indices include the split. Only the parent can edit that first anchor.
    pub inherited_start: bool,
    pub anchors: Vec<Anchor>,
    pub pick: Pick,
    pub virtual_radius: Option<f64>,
    pub flip: bool,
    pub body: bool,
    pub has_body: bool,
    pub replaced_bodies: Vec<String>,
    pub collapsed: bool,
    pub guide: Option<Value>,
    pub hover: Option<Value>,
    pub drag: Option<crate::cable_pick::CableDrag>,
    pub dragging: bool,
    // Only releases enter the command journal; never a pointer-move or a client polyline.
    pub pulls: Vec<Pull>,
    pub spans: Vec<Vec<Vec3>>,
    pub risks: Vec<Vec3>,
    pub length_mm: Option<f64>,
    pub report: Option<Value>,
    pub error: Option<String>,
    pub motion_source: MotionSource,
    pub from: f64,
    pub to: f64,
    pub samples: usize,
    pub study_samples: usize,
    pub against: Vec<u64>,
    pub motion: Option<Value>,
    pub motion_error: Option<String>,
    pub busy: bool,
    pub applying: bool,
    source: (u64, u64, u64),
    original: Layout,
    suggest_length: bool,
    // Only saved stock and an explicit Pin tie off lengths. A new cut is
    // distributed by the engine; previews never turn it into a fixed split.
    split: Option<Vec<f64>>,
    // A round trip in the length field must not turn a saved or pinned split
    // into an automatic one on the next pick. This is not an undo history.
    before_cut: Option<(Layout, Vec<Pull>)>,
    solved_lengths: Vec<f64>,
    saved_guide: Option<Value>,
    guide_choice: Guide,
    pub(crate) hover_edge: Option<Vec3>,
    before_drag: Option<Vec<Anchor>>,
    held: Option<Pull>,
    pulled_layout: Option<Layout>,
    check: Option<Value>,
    wanted: Option<Request>,
    settled: Option<Settled>,
    running: Option<Running>,
}

impl Default for CableDraft {
    fn default() -> Self {
        Self {
            route: None,
            name: String::new(),
            od: Some(4.0),
            flexible: true,
            cut_length: 100.0,
            min_bend_radius: None,
            inherited_start: false,
            anchors: Vec::new(),
            pick: Pick::Point,
            virtual_radius: None,
            flip: false,
            body: true,
            has_body: false,
            replaced_bodies: Vec::new(),
            collapsed: false,
            guide: None,
            hover: None,
            drag: None,
            dragging: false,
            pulls: Vec::new(),
            spans: Vec::new(),
            risks: Vec::new(),
            length_mm: None,
            report: None,
            error: None,
            motion_source: MotionSource::Current,
            from: 0.0,
            to: 120.0,
            samples: 13,
            study_samples: 2,
            against: Vec::new(),
            motion: None,
            motion_error: None,
            busy: false,
            applying: false,
            source: (0, 0, 0),
            original: Layout::default(),
            suggest_length: true,
            split: None,
            before_cut: None,
            solved_lengths: Vec::new(),
            saved_guide: None,
            guide_choice: Guide::Original,
            hover_edge: None,
            before_drag: None,
            held: None,
            pulled_layout: None,
            check: None,
            wanted: None,
            settled: None,
            running: None,
        }
    }
}

fn source(s: &Session) -> (u64, u64, u64) {
    (s.uid, s.doc_revision(), s.authoring_revision())
}

// The pick commands take shown points. The installed cable and checks use placed points.
pub(crate) fn placed(s: &Session) -> bool {
    s.active_component == 0 && s.pending_moves.is_empty() && s.pending_poses.is_none() && s.exploded.is_empty() && s.drag_preview.is_none()
}

pub(crate) fn open(app: &mut SolveApp, route: Option<u64>) {
    if !placed(&app.session) {
        app.set_status(crate::tr!(app, "cable.placed").to_owned(), true);
        return;
    }
    let mut draft = CableDraft { route, source: source(&app.session), ..Default::default() };
    if let Some(id) = route {
        let listed = match app.session.scratch().execute("route.list", &json!({})) {
            Ok(list) => list,
            Err(e) => return app.set_status(e.to_string(), true),
        };
        let row = listed["routes"].as_array().and_then(|rows| rows.iter().find(|r| r["route"] == id));
        let Some((r, saved)) = row.zip(app.session.doc.cable_routes.iter().find(|route| route.id == id)) else {
            return app.set_status(crate::tr!(app, "cable.changed").to_owned(), true);
        };
        if saved.section.is_some() {
            return app.set_status(crate::tr!(app, "cable.round_only").to_owned(), true);
        }
        draft.name.clone_from(&saved.name);
        draft.od = saved.od;
        let Some(anchors) = app.session.doc.route_effective_anchors(saved) else {
            return app.set_status(crate::tr!(app, "ui.cable.branch_start").to_owned(), true);
        };
        let Some(listed) = r["anchors"].as_array().filter(|rows| rows.len() == anchors.len()) else {
            return app.set_status(crate::tr!(app, "cable.changed").to_owned(), true);
        };
        draft.inherited_start = saved.from.is_some();
        draft.anchors = listed.iter().zip(&anchors).map(|(a, saved)| Anchor::listed(a, saved)).collect();
        draft.flexible = saved.lengths.is_some();
        if let Some(lengths) = &saved.lengths {
            draft.cut_length = lengths.iter().sum();
            draft.split = Some(lengths.clone());
            draft.suggest_length = false;
        }
        draft.min_bend_radius = saved.min_bend_radius;
        draft.saved_guide = r.get("support").filter(|v| !v.is_null()).cloned();
        draft.guide.clone_from(&draft.saved_guide);
        let state = app.session.model.state();
        for f in &app.session.doc.features {
            if matches!(f.kind, FeatureKind::CableBody { route, .. } if route == id) {
                draft.has_body = true;
                draft.replaced_bodies.extend(state.feature_body_names(f.id).into_iter().map(str::to_owned));
            }
        }
        draft.body = draft.has_body;
        draft.pick = Pick::None;
    }
    draft.original = draft.layout();
    app.cable_route = Some(draft);
}

pub(crate) fn cancel(app: &mut SolveApp) {
    app.cable_route = None;
}

pub(crate) fn escape(app: &mut SolveApp) -> bool {
    let Some(d) = &mut app.cable_route else { return false };
    if d.dragging || d.drag.is_some() {
        d.cancel_drag();
    } else {
        cancel(app);
    }
    true
}

impl CableDraft {
    pub(crate) fn length_edited(&mut self, previous: f64) {
        self.suggest_length = false;
        if self.split.is_some() || !self.pulls.is_empty() {
            let layout = Layout { cut_length: previous, ..self.layout() };
            self.before_cut = Some((layout, std::mem::take(&mut self.pulls)));
            self.split = None;
        }
        self.settled = None;
        self.pulled_layout = None;
        if let Some((layout, pulls)) = self.before_cut.take_if(|(layout, _)| layout.same_cut(self.cut_length))
            && layout.anchors == self.anchors
            && layout.flexible == self.flexible
        {
            self.cut_length = layout.cut_length;
            self.split = layout.split;
            self.pulls = pulls;
            self.pulled_layout = (!self.pulls.is_empty()).then(|| self.layout());
        } else {
            self.restore_saved_split();
        }
        self.wanted = None;
        self.check = None;
        self.applying = false;
        self.spans.clear();
        self.solved_lengths.clear();
        self.clear_report();
    }

    fn layout(&self) -> Layout {
        Layout { anchors: self.anchors.clone(), flexible: self.flexible, cut_length: self.cut_length, split: self.split.clone() }
    }

    // Point picks insert just before the end. Only the last run of sliding
    // eyes can pay for the new spans; earlier ties keep their exact lengths.
    // Until all the picks fit, leave the tail unsplit so a replacement or a
    // drag back into reach can still distribute it at the corrected points.
    fn split_tail(&self) -> Option<Vec<f64>> {
        let lengths = self.split.as_ref()?;
        if lengths.is_empty() || lengths.len() + 1 >= self.anchors.len() {
            return None;
        }
        let start = self.anchors.get(..lengths.len())?.iter().rposition(|a| !a.slides).unwrap_or(0);
        let points = self.anchors[start..].iter().map(|a| a.point).collect::<Option<Vec<_>>>()?;
        let tail = lengths_for_cut(&points, lengths[start..].iter().sum())?;
        Some(lengths[..start].iter().copied().chain(tail).collect())
    }

    // A temporary pick invalidates the pull journal. Removing it and restoring
    // the saved cut, in either order, still gets the saved ties back.
    fn restore_saved_split(&mut self) {
        if self.split.is_none() && self.original.split.is_some() && self.original.same_cut(self.cut_length) && self.original.anchors == self.anchors {
            self.cut_length = self.original.cut_length;
            self.split.clone_from(&self.original.split);
            self.before_cut = None;
        }
    }

    fn anchors_changed(&mut self) {
        self.restore_saved_split();
        if let Some(lengths) = self.split_tail() {
            self.split = Some(lengths);
        }
        self.reset_pull();
    }

    pub(crate) fn pick_point(&mut self, path: Vec<u64>, label: String, point: Vec3) {
        if self.applying || !point.is_finite() {
            return;
        }
        match self.pick {
            Pick::Replace(0) if self.inherited_start => return,
            Pick::Replace(i) => {
                if let Some(a) = self.anchors.get_mut(i) {
                    a.point = Some(point);
                    a.path = path;
                    a.label = label;
                }
            }
            Pick::Point if self.anchors.len() < MAX_ANCHORS => {
                let n = self.anchors.len();
                let interior = n >= 2;
                // Suggest 10% slack just once on the second pick. Subsequent
                // anchor moves test the chosen stock instead of stretching it.
                if n == 1
                    && self.suggest_length
                    && let Some(start) = self.anchors[0].point
                {
                    let reach = start.dist(point);
                    let cut = reach + reach / 10.0;
                    if cut.is_finite() && cut > 0.0 && cut < 1e7 {
                        self.cut_length = cut;
                        self.suggest_length = false;
                    }
                }
                self.anchors.insert(if interior { n - 1 } else { n }, Anchor { path, label, point: Some(point), ..Default::default() });
            }
            _ => return,
        }
        // Choosing the two ends finishes the initial pick. Add anchor stays active
        // for a row of clips before the same end; replacing one pick never does.
        let n = self.anchors.len();
        let inserting = self.pick == Pick::Point && n > 2 && n < MAX_ANCHORS;
        self.pick = if n < 2 || inserting { Pick::Point } else { Pick::None };
        self.anchors_changed();
    }

    pub(crate) fn remove(&mut self, i: usize) {
        if i == 0 && self.inherited_start {
            return;
        }
        if i < self.anchors.len() && !self.applying {
            if self.anchors.len() <= 2 {
                self.split = None;
            } else if let Some(lengths) = &mut self.split {
                // Remove end stock with its endpoint. A pending pick in the
                // unsplit tail hasn't tied off any material yet.
                if i == 0 && lengths.len() > 1 {
                    lengths.remove(0);
                    self.cut_length = lengths.iter().sum();
                } else if i + 1 == self.anchors.len() && i == lengths.len() {
                    lengths.pop();
                    self.cut_length = lengths.iter().sum();
                } else if i > 0 && i < lengths.len() {
                    let after = lengths.remove(i);
                    lengths[i - 1] += after;
                }
            }
            self.anchors.remove(i);
            self.pick = if self.anchors.len() < 2 { Pick::Point } else { Pick::None };
            self.anchors_changed();
        }
    }

    pub(crate) fn pick_edge(&mut self, edge: Vec3) {
        if self.pick == Pick::Guide && self.flexible && !self.applying {
            self.guide_choice = Guide::Edge(edge);
            self.hover_edge = None;
            self.hover = None;
            self.guide = Some(Value::Null);
            self.pick = Pick::None;
            self.reset_pull();
        }
    }

    pub(crate) fn hover_edge(&mut self, edge: Option<Vec3>) -> bool {
        let changed = self.hover_edge != edge;
        self.hover_edge = edge;
        changed
    }

    pub(crate) fn clear_guide(&mut self) {
        self.guide_choice = Guide::Removed;
        self.guide = None;
        self.pick = Pick::None;
        self.reset_pull();
    }

    pub(crate) fn drag_anchor(&mut self, index: usize, at: Vec3) {
        if index == 0 && self.inherited_start {
            return;
        }
        if !self.applying && at.is_finite() && self.anchors.get(index).is_some_and(|a| a.point.is_some()) {
            self.before_drag.get_or_insert_with(|| self.anchors.clone());
            self.dragging = true;
            if let Some(anchor) = self.anchors.get_mut(index) {
                anchor.point = Some(at);
            }
        }
    }

    pub(crate) fn drag_span(&mut self, pull: Pull) {
        if self.flexible && !self.applying {
            self.dragging = true;
            self.held = Some(pull);
        }
    }

    pub(crate) fn cancel_drag(&mut self) {
        if let Some(original) = self.before_drag.take() {
            self.anchors = original;
        }
        self.dragging = false;
        self.held = None;
        self.drag = None;
    }

    pub(crate) fn release(&mut self) {
        if let Some(pull) = self.held.take() {
            self.before_cut = None;
            self.pulls.push(pull);
            self.pulled_layout = Some(self.layout());
        } else if self.before_drag.take().is_some() {
            self.anchors_changed();
        }
        self.dragging = false;
        self.drag = None;
    }

    pub(crate) fn reset_pull(&mut self) {
        self.before_cut = None;
        self.pulls.clear();
        self.settled = None;
        self.pulled_layout = None;
    }

    /// Discard only the last release. In particular an unreachable grab must not
    /// force someone to start again from the original side of the cable.
    pub(crate) fn undo_pull(&mut self) {
        self.pulls.pop();
        if self.pulls.is_empty() {
            self.reset_pull();
        }
    }

    pub(crate) fn pin(&mut self) {
        if let Some(&pull) = self.pulls.last()
            && self.can_apply()
            && self.anchors.len() < MAX_ANCHORS
            && self.solved_lengths.len() + 1 == self.anchors.len()
            && let Some(&length) = self.solved_lengths.get(pull.span)
        {
            let mut lengths = self.solved_lengths.clone();
            let before = length * pull.fraction;
            lengths[pull.span] = before;
            lengths.insert(pull.span + 1, length - before);
            self.split = Some(lengths);
            self.anchors
                .insert(pull.span + 1, Anchor { point: Some(pull.point), label: crate::tr!("ui.cable.root").to_owned(), ..Default::default() });
            self.reset_pull();
            self.pick = Pick::None;
        }
    }

    fn check_params(&self) -> Value {
        let mut p = match self.motion_source {
            MotionSource::Current => json!({"current_pose":true}),
            MotionSource::Joint(joint) => json!({"joint":joint, "from":self.from, "to":self.to, "samples":self.samples}),
            MotionSource::Study(study) => json!({"study":study, "samples":self.study_samples}),
        };
        if self.flexible {
            p["installed"] = json!(true);
            if !self.against.is_empty() {
                p["solved_against"] = json!(self.against);
            }
        }
        p
    }

    pub(crate) fn check_motion(&mut self) {
        self.check = Some(self.check_params());
        if let Some(request) = &mut self.wanted {
            request.motion = None;
        }
        self.motion = None;
        self.motion_error = None;
    }

    pub(crate) fn can_apply(&self) -> bool {
        !self.busy
            && !self.applying
            && !self.dragging
            && self.error.is_none()
            && self.report.as_ref().is_some_and(|r| {
                let result = &r["shape"]["samples"][0]["result"];
                !self.flexible || result == "solved" || (result == "unfitted" && !self.body && !self.has_body)
            })
            && self.anchors.len() >= 2
            && self.anchors.iter().all(|a| a.point.is_some())
    }

    pub(crate) fn apply(&mut self) {
        if self.can_apply() {
            self.pick = Pick::None;
            self.applying = true;
        }
    }

    fn request(&self) -> Option<Request> {
        let n = self.anchors.len();
        if n < 2 || self.anchors.iter().any(|a| a.point.is_none()) {
            return None;
        }
        let mut params = json!({});
        if let Some(od) = self.od {
            params["od"] = json!(od);
        }
        if !self.name.trim().is_empty() {
            params["name"] = json!(if self.route.is_some() { self.name.as_str() } else { self.name.trim() });
        }
        if let Some(id) = self.route {
            params["route"] = json!(id);
        }
        if self.min_bend_radius.is_some() || self.route.is_some() {
            params["min_bend_radius"] = json!(self.min_bend_radius);
        }
        let switched = self.flexible != self.original.flexible;
        if self.route.is_none() || switched || self.anchors != self.original.anchors {
            // route.edit keeps `from` when omitted and takes only the branch's own anchors.
            let own = self.anchors.iter().enumerate().skip(usize::from(self.inherited_start));
            params["anchors"] = Value::Array(own.map(|(i, a)| a.params(self.flexible, i > 0 && i + 1 < n)).collect());
        }
        if self.flexible {
            if let Some(lengths) = &self.split {
                if lengths.len() + 1 < n {
                    // A drag can bring the pick into reach. Until then there is
                    // no valid split to send to the engine, even for a preview.
                    params["lengths"] = json!(self.split_tail()?);
                } else if self.split != self.original.split {
                    params["lengths"] = json!(lengths);
                }
            } else {
                // A saved installation always starts with a split. Without it,
                // even matching the old anchor count need not mean the same ties.
                params["cut_length"] = json!(self.cut_length);
            }
        } else if switched {
            params["lengths"] = Value::Null;
        }
        if self.route.is_some() && (!self.flexible || self.guide_choice != Guide::Original) && self.saved_guide.is_some() {
            params["guide"] = Value::Null;
        }
        let guide = |edge: Vec3| {
            let mut p = json!({"edge":xyz(edge), "flip":self.flip});
            if let Some(r) = self.virtual_radius {
                p["radius"] = json!(r);
            }
            p
        };
        let edge = match self.guide_choice {
            Guide::Edge(edge) if self.flexible => Some(guide(edge)),
            _ => None,
        };
        let hovered = if self.flexible && self.pick == Pick::Guide { self.hover_edge.map(guide) } else { None };
        let pulls = if self.flexible && self.before_drag.is_none() && hovered.is_none() { self.pulls.clone() } else { Vec::new() };
        Some(Request {
            params,
            edge,
            hovered,
            pulls,
            held: self.held,
            motion: self.check.clone(),
            add_body: self.body && !self.has_body,
            apply: self.applying,
        })
    }
}

/// A hover and a grip are preview-only. Apply replays the releases on the source
/// design, never on a frame that just happened to finish first.
#[derive(Clone, PartialEq)]
struct Request {
    params: Value,
    edge: Option<Value>,
    hovered: Option<Value>,
    pulls: Vec<Pull>,
    held: Option<Pull>,
    motion: Option<Value>,
    add_body: bool,
    apply: bool,
}

/// A single solved checkpoint for the next grab. The engine owns the installation.
/// A hold changes neither this checkpoint nor the design's undo stack.
struct Settled {
    request: Request,
    route: Value,
    guide: Option<Value>,
    view: Box<Session>,
}

impl Settled {
    fn matches(&self, new: &Request) -> bool {
        !new.apply
            && new.hovered.is_none()
            && self.request.params == new.params
            && self.request.edge == new.edge
            && new.pulls.starts_with(&self.request.pulls)
    }
}

struct Preview {
    settled: Option<Settled>,
    spans: Vec<Vec<Vec3>>,
    lengths: Vec<f64>,
    length_mm: Option<f64>,
    guide: Option<Value>,
    hover: bool,
    report: Option<Value>,
    motion: Option<Result<Value, String>>,
}

enum Answer {
    Show(Box<Preview>),
    Apply(Box<ComputedCommands>),
}

// Keep the failing operation across the worker boundary. Do not infer it from
// a kernel message or translate it on a worker thread.
enum Failure {
    Disconnected,
    Command(EngineError),
    Install(EngineError),
    Preview(EngineError),
    Body(EngineError),
}

impl From<EngineError> for Failure {
    fn from(e: EngineError) -> Self {
        Self::Command(e)
    }
}

impl Request {
    fn compute(self, session: Session, resume: Option<(Value, Option<Value>, usize)>) -> Result<Answer, Failure> {
        let cmd = if self.params.get("route").is_some() { "route.edit" } else { "route.create" };
        let stop = session.stop_token();
        let mut batch = session.compute_commands(&[], None)?;
        let hover = self.hovered.is_some();
        let (route, guide, done) = if let Some(saved) = resume {
            saved
        } else {
            let route = batch.execute_step(cmd, &self.params)?["route"].clone();
            let guide = if let Some(mut pick) = self.hovered.as_ref().or(self.edge.as_ref()).cloned() {
                pick["route"] = route.clone();
                Some(batch.execute_step("route.guide", &pick)?["guide"].clone())
            } else {
                None
            };
            (route, guide, 0)
        };
        let mut p = json!({"route":route});
        let installed = batch.computed_doc().cable_routes.iter().find(|r| route == r.id);
        let flexible = installed.is_some_and(|r| r.lengths.is_some());
        // An existing cable with no accepted seed is intentional too. A check,
        // rename or body alone must not install a cold solve at today's pose.
        let laying_out = self.edge.is_some() || ["anchors", "lengths", "cut_length", "guide"].iter().any(|key| self.params.get(*key).is_some());
        let accept = laying_out && flexible && installed.is_some_and(|r| r.accepted.is_none());
        for pull in self.pulls.iter().skip(done) {
            batch.execute_step("route.accept", &json!({"route":route, "pull":pull.params()})).map_err(Failure::Install)?;
        }
        if self.pulls.is_empty() && accept && self.held.is_none() && !hover {
            batch.execute_step("route.accept", &p).map_err(Failure::Install)?;
        }
        if self.apply {
            if self.add_body {
                batch.execute_step("route.body", &p).map_err(Failure::Body)?;
            }
            if let Some(id) = route.as_u64() {
                batch.check_cable_bodies(id).map_err(Failure::Body)?;
            }
            batch.coalesce_undo(solidcraft_engine::find_command(cmd).map_or(cmd, |spec| spec.label));
            return Ok(Answer::Apply(Box::new(batch)));
        }
        if let Some(held) = self.held {
            p["pull"] = held.params();
        }
        // Keep read-only checks out of the mutable transaction. They can neither
        // grow its history nor change the pose a later pull starts from.
        let mut view = batch.preview_copy(stop);
        let shape = view.execute("route.preview", &p).map_err(Failure::Preview)?;
        let lengths = shape["spans"].as_array().into_iter().flatten().filter_map(|s| s["length_mm"].as_f64()).collect();
        let spans = shape["spans"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| s["points"].as_array().into_iter().flatten().filter_map(point).collect())
            .collect();
        let length_mm = shape["length_mm"].as_f64();
        // Never show the unheld cable's bend report on the held centreline.
        let report = if self.held.is_some() || hover {
            None
        } else {
            let mut check = json!({"route":route,"current_pose":true});
            if flexible {
                check["installed"] = json!(true);
            }
            Some(view.execute("route.check", &check)?)
        };
        let motion = self.motion.clone().map(|mut params| {
            params["route"] = route.clone();
            view.execute("route.check", &params).map_err(|e| e.to_string())
        });
        let settled = (self.held.is_none() && !hover && !self.pulls.is_empty()).then(|| Settled {
            request: self,
            route,
            guide: guide.clone(),
            view: Box::new(view),
        });
        Ok(Answer::Show(Box::new(Preview { settled, spans, lengths, length_mm, guide, hover, report, motion })))
    }
}

struct Running {
    stop: Stop,
    reply: Receiver<Result<Answer, Failure>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

impl Running {
    fn start(app: &SolveApp, request: Request, settled: Option<&Settled>, ctx: &egui::Context) -> Result<Self, String> {
        let (send, reply) = channel();
        let stop = Stop::default();
        let (scratch, resume) = match settled.filter(|s| s.matches(&request)) {
            Some(s) => (s.view.scratch_until(stop.clone()), Some((s.route.clone(), s.guide.clone(), s.request.pulls.len()))),
            None => (app.session.scratch_until(stop.clone()), None),
        };
        let ctx = ctx.clone();
        let token = stop.clone();
        let compute = move || {
            let answer = token.within(|| request.compute(scratch, resume));
            let _ = send.send(answer);
            ctx.request_repaint();
        };
        #[cfg(not(target_arch = "wasm32"))]
        if app.apply_off_thread.is_some() {
            solidcraft_engine::kernel::kernel_thread("cable route").spawn(compute).map_err(|e| e.to_string())?;
            return Ok(Self { stop, reply });
        }
        compute();
        Ok(Self { stop, reply })
    }
}

fn risks(report: &Value) -> Vec<Vec3> {
    let shape = &report["shape"];
    let mut result = Vec::new();
    // Only the single current pose is drawn. A direction-only violation has
    // no measured position; its tightest fitted arc may be on a different span.
    if shape["poses_below_radius"] == 1 && shape["turn_below_radius"].is_null() {
        result.extend(point(&shape["tightest"]["at"]));
    }
    result.extend(point(&shape["self_contact"]["at"]));
    result.extend(point(&report["path_bend_risk"]["at"]));
    result
}

#[test]
fn cable_turn_does_not_mark_an_unrelated_fitted_arc() {
    let mut report = json!({"shape":{
        "poses_below_radius":1, "turn_below_radius":{"sample":0,"span":1},
        "tightest":{"sample":0,"span":0,"radius_mm":715.0,"at":[1,2,3]},
        "self_contact":{"at":[4,5,6]}
    }});
    assert_eq!(risks(&report), [Vec3::new(4.0, 5.0, 6.0)]);
    report["shape"]["turn_below_radius"] = Value::Null;
    assert_eq!(risks(&report), [Vec3::new(1.0, 2.0, 3.0), Vec3::new(4.0, 5.0, 6.0)]);
}

impl CableDraft {
    fn clear_report(&mut self) {
        self.report = None;
        self.motion = None;
        self.motion_error = None;
        self.hover = None;
        self.risks.clear();
        self.length_mm = None;
        self.error = None;
    }

    fn refresh(&mut self, app: &SolveApp) {
        if self.pick != Pick::Guide {
            self.hover_edge = None;
        }
        if !self.dragging && self.pulled_layout.as_ref().is_some_and(|original| *original != self.layout()) {
            self.reset_pull();
        }
        if self.check.as_ref().is_some_and(|check| *check != self.check_params()) || self.dragging || self.applying || self.hover_edge.is_some() {
            self.check = None;
        }
        let Some(mut request) = self.request() else {
            if let Some(job) = &self.running {
                job.stop.stop();
            }
            self.wanted = None;
            self.busy = false;
            self.applying = false;
            self.check = None;
            self.settled = None;
            self.spans.clear();
            self.solved_lengths.clear();
            self.clear_report();
            if self.inherited_start && self.anchors.first().is_some_and(|a| a.point.is_none()) {
                self.error = Some(crate::tr!(app, "ui.cable.branch_start").to_owned());
            } else if self.anchors.iter().any(|a| a.point.is_none()) {
                self.error = Some(crate::tr!(app, "ui.cable.missing").to_owned());
            } else if self.anchors.len() >= 2 {
                self.error = Some(crate::tr!(app, "ui.cable.short_section").to_owned());
            }
            return;
        };
        if self.wanted.as_ref() == Some(&request) {
            return;
        }
        if let Some(previous) = &self.wanted {
            let mut geometry = previous.clone();
            geometry.motion.clone_from(&request.motion);
            geometry.apply = request.apply;
            if geometry != request {
                request.motion = None;
                self.check = None;
                // Do not turn Apply into permission to save an edit made while it ran.
                self.applying = false;
                request.apply = false;
            }
        }
        if let Some(job) = &self.running {
            job.stop.stop();
        }
        if request.apply {
            // Same input: keep the solved centreline if only its body fails.
            self.motion = None;
            self.motion_error = None;
        } else {
            self.clear_report();
            self.solved_lengths.clear();
        }
        self.busy = true;
        self.wanted = Some(request);
    }

    pub(super) fn start_if_needed(&mut self, app: &SolveApp, ctx: &egui::Context) {
        self.refresh(app);
        if self.running.is_none()
            && self.busy
            && let Some(request) = self.wanted.clone()
        {
            match Running::start(app, request, self.settled.as_ref(), ctx) {
                Ok(job) => self.running = Some(job),
                Err(e) => {
                    self.error = Some(e);
                    self.busy = false;
                    self.applying = false;
                    if let Some(request) = &mut self.wanted {
                        request.apply = false;
                    }
                }
            }
        }
    }

    fn show(&mut self, preview: Preview) {
        if preview.settled.is_some() {
            self.settled = preview.settled;
        }
        self.spans = preview.spans;
        self.solved_lengths = preview.lengths;
        self.length_mm = preview.length_mm;
        if preview.hover {
            self.hover = preview.guide;
        } else if self.flexible && matches!(self.guide_choice, Guide::Edge(_)) {
            self.guide = preview.guide;
        }
        self.report = preview.report;
        if let Some(report) = &self.report {
            self.risks = risks(report);
        }
        match preview.motion {
            Some(Ok(report)) => self.motion = Some(report),
            Some(Err(e)) => self.motion_error = Some(e),
            None => {}
        }
    }
}

/// At most one job per open draft. Superseded inputs stop that job, but we also throw
/// its answer away if it finished just before cancellation. Only the newest request
/// starts next; a hundred pointer events cannot queue a hundred assembly rebuilds.
pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut d) = app.cable_route.take() else { return };
    if d.source != source(&app.session) || !placed(&app.session) {
        app.set_status(crate::tr!(app, "cable.changed").to_owned(), true);
        return;
    }
    if app.file_load_holds() || app.file_picker.is_some() || app.saving.is_some() || crate::edit_in_place::saving_finish_host(app) {
        app.cable_route = Some(d);
        return;
    }
    d.start_if_needed(app, ctx);
    if let Some(job) = &d.running {
        let result = match job.reply.try_recv() {
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(Failure::Disconnected)),
            Ok(result) => Some(result),
        };
        if let Some(answer) = result {
            let obsolete = job.stop.is_stopped();
            d.running = None;
            if obsolete {
                ctx.request_repaint();
            } else {
                d.busy = false;
                d.applying = false;
                // On refusal keep the message on this exact input until the next edit.
                if let Some(request) = &mut d.wanted {
                    request.apply = false;
                }
                match answer {
                    Ok(Answer::Show(preview)) => d.show(*preview),
                    // This batch cannot overtake an earlier move held for a weld bead.
                    Ok(Answer::Apply(_)) if crate::weld_wait::refuses(app) => {}
                    Ok(Answer::Apply(batch)) => match app.session.accept_commands(*batch) {
                        Ok(replies) => {
                            for (id, reply) in replies {
                                let _ = app.command_completed(&id, Ok(reply));
                            }
                            return;
                        }
                        Err(e) => d.error = Some(e.to_string()),
                    },
                    Err(e) => {
                        if !matches!(e, Failure::Body(_)) {
                            d.clear_report();
                            d.spans.clear();
                        }
                        let reason = |e: EngineError| crate::i18n::tr_diagnostic(&e.to_string());
                        d.error = Some(match e {
                            Failure::Disconnected => crate::tr!(app, "cable.failed").to_owned(),
                            Failure::Command(e) => e.to_string(),
                            Failure::Install(e) => crate::tr!(app, "ui.cable.install_failed", reason = &reason(e)),
                            Failure::Preview(e) => crate::tr!(app, "ui.cable.preview_failed", reason = &reason(e)),
                            Failure::Body(e) => crate::tr!(app, "ui.cable.body_failed", reason = &reason(e)),
                        });
                    }
                }
            }
        }
    }
    app.cable_route = Some(d);
}
