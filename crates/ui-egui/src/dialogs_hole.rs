//! The Hole dialog's section (#2171): a cut through the hole as its options make it (simple,
//! counterbore or countersink; to a depth, to an object or through all; a flat or an angled
//! tip; tapped), with each size typed in a field beside the dimension it sets. The picture is
//! schematic: its widths follow the diameters loosely, its heights line up with the fields.
//! Hovering a field, or typing in it, lights its dimension.

use egui::{Color32, Pos2, Rect, Shape, Stroke, pos2, vec2};
use solidcraft_engine::doc::expr::Kind as ValueKind;

use crate::dialogs::{HoleOpts, Kind};
use crate::ui_kit::FigureSlot;
use solidcraft_theme::Tokens;

/// A size the section shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dim {
    /// The counterbore's or the countersink's diameter, across the top.
    TopDiameter,
    CbDepth,
    CsAngle,
    Depth,
    ThreadDepth,
    Diameter,
    TipAngle,
    /// The far-side seat's sizes (#17908), at the bottom: its depth or angle, then its diameter
    /// across the face the hole comes out of.
    FarDepth,
    FarAngle,
    FarDiameter,
}

impl Dim {
    /// The field's name, as the rows had it (scenarios find `dialog:<name>`). `kind` is the
    /// Hole Type for the near-side sizes, and the Far Side choice for the far ones.
    pub(crate) fn label(self, kind: usize) -> &'static str {
        match self {
            Dim::FarDiameter if kind == 2 => "ui.hole_far_cs_diameter",
            Dim::FarDiameter => "ui.hole_far_cb_diameter",
            Dim::FarDepth => "ui.hole_far_cb_depth",
            Dim::FarAngle => "ui.hole_far_cs_angle",
            Dim::TopDiameter if kind == 2 => "Countersink Ø",
            Dim::TopDiameter => "Counterbore Ø",
            Dim::CbDepth => "Counterbore depth",
            Dim::CsAngle => "Countersink angle",
            Dim::Depth => "Depth",
            Dim::ThreadDepth => "Thread depth",
            Dim::Diameter => "Diameter",
            Dim::TipAngle => "Tip Angle",
        }
    }
}

/// The clearance fits, as the Hole dialog lists them: (label id, the command's `fit`).
pub(crate) const CLEARANCE_FITS: [(&str, &str); 3] = [("ui.fit_close", "close"), ("ui.fit_normal", "normal"), ("ui.fit_loose", "loose")];
/// The normal fit's index in [`CLEARANCE_FITS`], the default.
pub(crate) const NORMAL_FIT: usize = 1;

/// ISO 273's diameter for the clearance options' bolt size and fit; none for a size outside
/// the table.
pub(crate) fn clearance_table_diameter(opts: &HoleOpts) -> Option<f64> {
    let (_, fit) = CLEARANCE_FITS.get(opts.clearance_fit)?;
    solidcraft_engine::cmd::clearance_diameter(&opts.clearance_size, fit)
}

/// The screw heads a clearance counterbore or countersink can be sized to: (label id, the
/// command's `head`; none for a recess typed by hand). New heads go at the end: presets keep a
/// head by its place here.
pub(crate) const SCREW_HEADS: [(&str, Option<&str>); 4] =
    [("None", None), ("ui.head_socket", Some("ISO 4762")), ("ui.head_button", Some("ISO 7380-1")), ("ui.head_countersunk", Some("ISO 10642"))];

/// The Hole Type a head's recess is (the dialog's: 1 counterbore, 2 countersink): a countersunk
/// head sits in a countersink, a cap screw's in a counterbore.
pub(crate) fn head_hole_kind(standard: &str) -> usize {
    if standard == "ISO 10642" { 2 } else { 1 }
}

/// The options' screw head, if it is one for a hole of Hole Type `kind`.
fn head_for(opts: &HoleOpts, kind: usize) -> Option<&'static str> {
    SCREW_HEADS.get(opts.head)?.1.filter(|standard| head_hole_kind(standard) == kind)
}

/// The recess the options' screw head makes for their bolt size in a hole of Hole Type `kind`,
/// with the command's default gap, as the dialog's fields take it: a counterbore's diameter and
/// depth, or a countersink's diameter and angle. None without a head of that kind, or for a size
/// the head's standard does not have.
pub(crate) fn head_texts(opts: &HoleOpts, kind: usize) -> Option<(String, String)> {
    let standard = head_for(opts, kind)?;
    match kind {
        2 => solidcraft_engine::cmd::head_countersink(standard, &opts.clearance_size).map(|d| (format!("{d} mm"), "90 deg".to_string())),
        _ => solidcraft_engine::cmd::head_counterbore(standard, &opts.clearance_size).map(|(d, h)| (format!("{d} mm"), format!("{h} mm"))),
    }
}

/// The counterbore the options' screw head makes for their bolt size, with the command's
/// default gap: (diameter, depth) as the counterbore fields take them. None without a cap screw
/// head, or for a size the head's standard does not have.
pub(crate) fn head_counterbore_texts(opts: &HoleOpts) -> Option<(String, String)> {
    head_texts(opts, 1)
}

/// Why a clearance recess's head gives no recess in a hole of Hole Type `kind`: the head's
/// standard has no head for the bolt size. None when it does, or without a head of that kind.
pub(crate) fn head_problem_for(opts: &HoleOpts, kind: usize) -> Option<String> {
    let standard = head_for(opts, kind)?;
    head_texts(opts, kind).is_none().then(|| tr!("hole.no_head", standard = standard, size = opts.clearance_size.trim()))
}

/// [`head_problem_for`] a counterbore.
pub(crate) fn head_problem(opts: &HoleOpts) -> Option<String> {
    head_problem_for(opts, 1)
}

/// A clearance recess's Head row, for a hole of Hole Type `kind`: a counterbore lists the cap
/// screw heads it seats (ISO 4762 socket head, ISO 7380-1 button head), a countersink the
/// countersunk head (ISO 10642). A new head or bolt size fills the recess's fields (`top`, the
/// diameter, and `second`, the counterbore's depth or the countersink's angle) with the head's and
/// its gap, which stay editable; OK then sends `head`, and a field only when it was changed. A head
/// of the other Hole Type (chosen before the type changed) counts as none.
pub(crate) fn head_row(ui: &mut egui::Ui, opts: &mut HoleOpts, kind: usize, top: &mut String, second: &mut String) {
    // The heads this Hole Type lists, by their place in `SCREW_HEADS`: None first.
    let listed: Vec<usize> =
        (0..SCREW_HEADS.len()).filter(|i| SCREW_HEADS.get(*i).and_then(|h| h.1).is_none_or(|s| head_hole_kind(s) == kind)).collect();
    if !listed.contains(&opts.head) {
        opts.head = 0;
    }
    crate::dialogs::form_row(ui, "ui.screw_head", |ui| {
        let labels: Vec<&str> = listed.iter().filter_map(|i| SCREW_HEADS.get(*i).map(|h| h.0)).collect();
        let mut selected = listed.iter().position(|i| *i == opts.head).unwrap_or(0);
        crate::dialogs::combo(ui, "hole_screw_head", &labels, &mut selected);
        opts.head = listed.get(selected).copied().unwrap_or(0);
    });
    if opts.head == 0 {
        opts.head_filled = None;
        return;
    }
    let key = (opts.head, opts.clearance_size.trim().to_string());
    if opts.head_filled.as_ref() != Some(&key) {
        if let Some((d, h)) = head_texts(opts, kind) {
            *top = d;
            *second = h;
        }
        opts.head_filled = Some(key);
    }
    if let Some(problem) = head_problem_for(opts, kind) {
        crate::dialogs::form_row(ui, "", |ui| {
            ui.label(egui::RichText::new(problem).color(Tokens::get().warning));
        });
    }
}

/// The Clearance tap type's rows: the bolt size, the fit, and the hole's diameter, the table's
/// as an editable default (as the tap drill is for a tapped hole). A new size or fit goes back
/// to its own diameter. Returns whether Enter was accepted in the diameter field.
pub(crate) fn clearance_rows(ui: &mut egui::Ui, opts: &mut HoleOpts) -> bool {
    let sizes = solidcraft_engine::cmd::clearance_sizes();
    let labels: Vec<&str> = sizes.iter().map(String::as_str).collect();
    let before = (opts.clearance_size.clone(), opts.clearance_fit);
    crate::dialogs::form_row(ui, "Size", |ui| {
        let mut selected = sizes.iter().position(|s| s.eq_ignore_ascii_case(opts.clearance_size.trim())).unwrap_or(0);
        crate::dialogs::combo(ui, "hole_clearance_size", &labels, &mut selected);
        if let Some(size) = sizes.get(selected) {
            opts.clearance_size.clone_from(size);
        }
    });
    crate::dialogs::form_row(ui, "ui.clearance_fit", |ui| {
        let fits: Vec<&str> = CLEARANCE_FITS.iter().map(|f| f.0).collect();
        let mut selected = opts.clearance_fit.min(CLEARANCE_FITS.len() - 1);
        crate::dialogs::combo(ui, "hole_clearance_fit", &fits, &mut selected);
        opts.clearance_fit = selected;
    });
    if (opts.clearance_size.clone(), opts.clearance_fit) != before {
        opts.clearance_diameter = None;
    }
    let mut enter = false;
    crate::dialogs::form_row(ui, "ui.clearance_diameter", |ui| match clearance_table_diameter(opts) {
        Some(d) => {
            let default = format!("{d} mm");
            let fit = CLEARANCE_FITS.get(opts.clearance_fit).map_or("", |f| solidcraft_ui_text::tr_by_id(f.0));
            let mm = format!("{d}");
            let tip = tr!("hole.clearance_tip", size = opts.clearance_size.as_str(), fit = fit, diameter = mm.as_str());
            let mut text = opts.clearance_diameter.clone().unwrap_or_else(|| default.clone());
            let (submitted, changed) = crate::ui_kit::text_field_tip(ui, &mut text, &default, &tip);
            if changed {
                opts.clearance_diameter = (text.trim() != default && !text.trim().is_empty()).then_some(text);
            }
            enter = submitted;
        }
        None => {
            ui.label(tr!("thread.select_size"));
        }
    });
    enter
}

/// Whether the Hole window offers a far-side seat (#17908): for a hole that comes out of the part
/// (Through All, To Object), and for one that already has a seat, such as a hole whose depth ends
/// on its far face, so an edit keeps that seat. The engine refuses a seat on a hole that doesn't
/// come out.
pub(crate) fn far_side_offered(opts: &HoleOpts, to_object: bool) -> bool {
    opts.all || to_object || opts.far != 0
}

/// The sizes a hole of type `kind` takes, top to bottom: a depth unless it goes through all or
/// to an object, a diameter unless tapped or a clearance hole, and a tip angle for an angled
/// bottom independently of the entry recess.
pub(crate) fn dims(kind: usize, opts: &HoleOpts, to_object: bool) -> Vec<Dim> {
    let mut v = match kind {
        1 => vec![Dim::TopDiameter, Dim::CbDepth],
        2 => vec![Dim::TopDiameter, Dim::CsAngle],
        _ => Vec::new(),
    };
    if !opts.all && !to_object {
        v.push(Dim::Depth);
    }
    if opts.tapped && !opts.thread_full_depth {
        v.push(Dim::ThreadDepth);
    }
    if !opts.tapped && !opts.clearance {
        v.push(Dim::Diameter);
    }
    if opts.angled && !opts.all {
        v.push(Dim::TipAngle);
    }
    // The far-side seat, where a hole that comes out of the part comes out (#17908).
    if far_side_offered(opts, to_object) {
        match opts.far {
            1 => v.extend([Dim::FarDepth, Dim::FarDiameter]),
            2 => v.extend([Dim::FarAngle, Dim::FarDiameter]),
            _ => {}
        }
    }
    v
}

/// Tapped bores use the thread service's drill for the size, of any series: the size a text
/// parameter or expression comes to now. A custom size's draft or a Custom series' row with an
/// error must not illustrate its stale, last valid designation.
pub(crate) fn bore_diameter(
    doc: &solidcraft_engine::doc::Document,
    diameter: &str,
    opts: &HoleOpts,
    eval: &dyn Fn(&str, ValueKind) -> Option<f64>,
) -> Option<f64> {
    if opts.clearance {
        match opts.clearance_diameter.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
            Some(d) => eval(d, ValueKind::Length).filter(|v| v.is_finite() && *v > 0.0),
            None => clearance_table_diameter(opts),
        }
    } else if opts.tapped {
        if crate::dialogs_thread::hole_thread_error(opts).is_some() {
            return None;
        }
        match opts.drill.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
            Some(drill) => eval(drill, ValueKind::Length).filter(|v| v.is_finite() && *v > 0.0),
            None => crate::dialogs_thread::default_drill(&crate::dialogs_thread::evaluated_designation(doc, &opts.thread)),
        }
    } else {
        eval(diameter, ValueKind::Length).filter(|v| v.is_finite() && *v > 0.0)
    }
}

/// What the picture is drawn from.
struct Section {
    kind: usize,
    through: bool,
    to_object: bool,
    angled: bool,
    tapped: bool,
    /// A clearance hole: the bolt's shank is drawn through it.
    clearance: bool,
    /// A schematic fraction: known blind extents use the entered lengths. To Object and
    /// Through All have no typed drill length, so partial tapping is shown as a shorter span.
    thread_fraction: f32,
    /// The bore's diameter over the counterbore's or countersink's (1 for a simple hole).
    ratio: f32,
    /// Countersink: head clearance pocket depth over countersink diameter (0 when none).
    head_clearance: f32,
    /// Half the countersink's and the tip's angles (radians).
    cs_half: f32,
    tip_half: f32,
    /// The far-side seat (#17908): 0 none, 1 counterbore, 2 countersink; the bore's diameter over
    /// the seat's, and half the far countersink's angle (radians).
    far: usize,
    far_ratio: f32,
    far_half: f32,
}

/// A choice in one of the dialog's dropdowns, which [`preview`] applies to a copy of the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    /// Distance, To Object or All, by index.
    Extents(usize),
    /// Simple, Counterbore or Countersink, by index.
    Type(usize),
    /// Simple, Clearance or Tapped, by index.
    Tap(usize),
    Angled(bool),
}

/// A small section of the hole the form would make with `choice` picked, without its sizes:
/// what a dropdown option shows while hovered, so its name need not be known to pick it.
pub(crate) fn preview(
    doc: &solidcraft_engine::doc::Document,
    ui: &mut egui::Ui,
    form: &Kind,
    to_object: bool,
    choice: Choice,
    eval: &dyn Fn(&str, ValueKind) -> Option<f64>,
) {
    let mut k = form.clone();
    let mut to_object = to_object;
    let Kind::Hole { kind, opts, .. } = &mut k else { return };
    match choice {
        Choice::Extents(e) => {
            opts.all = e == 2;
            to_object = e == 1;
        }
        Choice::Type(t) => *kind = t,
        Choice::Tap(i) => {
            opts.clearance = i == 1;
            opts.tapped = i == 2;
        }
        Choice::Angled(on) => opts.angled = on,
    }
    let Some(s) = section(doc, &k, to_object, eval) else { return };
    let t = Tokens::get();
    let (r, _) = ui.allocate_exact_size(vec2(t.form_label_width, t.control_height * 3.5), egui::Sense::hover());
    // `paint` keeps the right of its picture for dimensions; with none, the material fills `r`.
    let w = r.width() / 0.64;
    let pic = Rect::from_min_size(pos2(r.left() - 0.04 * w, r.top() - 6.0), vec2(w, r.height() + 6.0));
    paint(ui.painter(), pic, &s, &[]);
}

/// What the form's hole looks like, for its picture.
fn section(doc: &solidcraft_engine::doc::Document, k: &Kind, to_object: bool, eval: &dyn Fn(&str, ValueKind) -> Option<f64>) -> Option<Section> {
    let Kind::Hole { diameter, depth, kind, cb_diameter, cb_depth, cs_diameter, cs_angle, opts } = k else { return None };
    let kind = *kind;
    let len = |e: &str| eval(e, ValueKind::Length).filter(|v| v.is_finite() && *v > 0.0);
    let angle = |e: &str, lo: f64, hi: f64, or: f64| eval(e, ValueKind::Angle).filter(|v| v.is_finite()).map_or(or, |v| (v / 2.0).clamp(lo, hi));
    let top = if kind == 2 { cs_diameter.as_str() } else { cb_diameter.as_str() };
    let bore = bore_diameter(doc, diameter, opts, eval);
    let ratio = match (bore, len(top)) {
        (Some(d), Some(t)) if kind != 0 => (d / t).clamp(0.3, 0.8) as f32,
        _ if kind != 0 => 0.55,
        _ => 1.0,
    };
    let hc = if kind == 2 { len(opts.head_clearance.as_str()).unwrap_or(0.0) } else { 0.0 };
    let head_clearance = match len(cs_diameter.as_str()) {
        Some(d) if kind == 2 && hc > 0.0 => (hc / d).clamp(0.1, 2.0) as f32,
        _ => 0.0,
    };
    // A far seat is only sent for a hole that comes out of the part; drawn, the hole then runs
    // through the block to it.
    let far = if far_side_offered(opts, to_object) { opts.far } else { 0 };
    let far_ratio = match (bore, len(opts.far_diameter.as_str())) {
        (Some(d), Some(f)) => (d / f).clamp(0.3, 0.8) as f32,
        _ => 0.55,
    };
    let section = Section {
        far,
        far_ratio,
        far_half: angle(opts.far_angle.as_str(), 0.35, 1.3, std::f64::consts::FRAC_PI_4) as f32,
        kind,
        through: opts.all || far != 0,
        to_object,
        angled: opts.angled,
        tapped: opts.tapped,
        clearance: opts.clearance,
        thread_fraction: if opts.thread_full_depth {
            1.0
        } else if !opts.all && !to_object {
            let recess = match kind {
                1 => len(cb_depth.as_str()).unwrap_or(0.0),
                2 => match (bore, len(cs_diameter.as_str())) {
                    (Some(d), Some(top)) => hc + (top - d).max(0.0) / (2.0 * angle(cs_angle.as_str(), 0.35, 1.3, std::f64::consts::FRAC_PI_4).tan()),
                    _ => 0.0,
                },
                _ => 0.0,
            };
            match (len(opts.thread_depth.as_str()), len(depth.as_str()).filter(|d| *d > recess)) {
                (Some(thread), Some(drill)) => (thread / (drill - recess)).clamp(0.05, 1.0) as f32,
                _ => 0.55,
            }
        } else {
            0.55
        },
        ratio,
        head_clearance,
        cs_half: angle(cs_angle.as_str(), 0.35, 1.3, std::f64::consts::FRAC_PI_4) as f32,
        tip_half: angle(opts.tip_angle.as_str(), 0.5, 1.3, 1.03) as f32,
    };
    Some(section)
}

/// The section and its sizes (`ui_kit::figure_rows`): the picture in the label column, the
/// fields beside it. Returns whether Enter was accepted in a field.
pub(crate) fn rows(
    doc: &solidcraft_engine::doc::Document,
    ui: &mut egui::Ui,
    k: &mut Kind,
    to_object: bool,
    eval: &dyn Fn(&str, ValueKind) -> Option<f64>,
) -> bool {
    let Some(section) = section(doc, k, to_object, eval) else { return false };
    let Kind::Hole { diameter, depth, kind, cb_diameter, cb_depth, cs_diameter, cs_angle, opts } = k else { return false };
    let kind = *kind;
    let dims = dims(kind, opts, to_object);
    // The fields in `dims`' order, each value taken once.
    let mut fields: Vec<(&str, &mut String)> = Vec::with_capacity(dims.len());
    match kind {
        1 => {
            fields.push((Dim::TopDiameter.label(kind), cb_diameter));
            fields.push((Dim::CbDepth.label(kind), cb_depth));
        }
        2 => {
            fields.push((Dim::TopDiameter.label(kind), cs_diameter));
            fields.push((Dim::CsAngle.label(kind), cs_angle));
        }
        _ => {}
    }
    if dims.contains(&Dim::Depth) {
        fields.push((Dim::Depth.label(kind), depth));
    }
    if dims.contains(&Dim::ThreadDepth) {
        fields.push((Dim::ThreadDepth.label(kind), &mut opts.thread_depth));
    }
    if dims.contains(&Dim::Diameter) {
        fields.push((Dim::Diameter.label(kind), diameter));
    }
    if dims.contains(&Dim::TipAngle) {
        fields.push((Dim::TipAngle.label(kind), &mut opts.tip_angle));
    }
    let far = opts.far;
    if dims.contains(&Dim::FarDepth) {
        fields.push((Dim::FarDepth.label(far), &mut opts.far_depth));
    }
    if dims.contains(&Dim::FarAngle) {
        fields.push((Dim::FarAngle.label(far), &mut opts.far_angle));
    }
    if dims.contains(&Dim::FarDiameter) {
        fields.push((Dim::FarDiameter.label(far), &mut opts.far_diameter));
    }
    crate::ui_kit::figure_rows(ui, "hole section", &mut fields, |painter, pic, slots| {
        let slots: Vec<(Dim, Rect, bool)> = dims.iter().zip(slots).map(|(d, s): (&Dim, &FigureSlot)| (*d, s.rect, s.hot)).collect();
        paint(painter, pic, &section, &slots);
    })
}

/// A small filled arrowhead at `tip`, pointing away from `from`.
fn head(p: &egui::Painter, tip: Pos2, from: Pos2, col: Color32) {
    let d = (tip - from).normalized();
    let n = vec2(-d.y, d.x);
    p.add(Shape::convex_polygon(vec![tip, tip - d * 6.0 + n * 2.5, tip - d * 6.0 - n * 2.5], col, Stroke::NONE));
}

/// A dimension line from `a` to `b` with arrowheads at both ends.
fn dimension(p: &egui::Painter, a: Pos2, b: Pos2, stroke: Stroke) {
    p.line_segment([a, b], stroke);
    if a.distance(b) < 14.0 {
        // Short partial depths need outward arrows rather than overlapping heads.
        let d = (b - a).normalized();
        head(p, a, a - d * 8.0, stroke.color);
        head(p, b, b + d * 8.0, stroke.color);
    } else {
        head(p, a, b, stroke.color);
        head(p, b, a, stroke.color);
    }
}

/// An arc about `c` of radius `r` between the directions at `from` and `to` (radians, screen y
/// down), with arrowheads at both ends; returns its middle.
fn angle_arc(p: &egui::Painter, c: Pos2, r: f32, from: f32, to: f32, stroke: Stroke) -> Pos2 {
    let at = |a: f32| c + vec2(a.cos(), a.sin()) * r;
    let pts: Vec<Pos2> = (0..=16).map(|k| at(from + (to - from) * k as f32 / 16.0)).collect();
    p.add(Shape::line(pts.clone(), stroke));
    if let (Some(a), Some(a2), Some(b), Some(b2)) = (pts.first(), pts.get(2), pts.last(), pts.get(14)) {
        head(p, *a, *a2, stroke.color);
        head(p, *b, *b2, stroke.color);
    }
    at((from + to) / 2.0)
}

/// Diagonal hatching across `r` (a cut through material).
fn hatch(p: &egui::Painter, r: Rect, stroke: Stroke) {
    let step = 7.0;
    let mut x = r.left() - r.height();
    while x < r.right() {
        // The line x + s, bottom - s for s in 0..height, clipped to the rectangle.
        let (s0, s1) = ((r.left() - x).max(0.0), (r.right() - x).min(r.height()));
        if s1 > s0 {
            p.line_segment([pos2(x + s0, r.bottom() - s0), pos2(x + s1, r.bottom() - s1)], stroke);
        }
        x += step;
    }
}

/// Draw the section into `pic`, its dimensions at the heights of the fields in `slots`, each
/// with a leader to its field.
fn paint(p: &egui::Painter, pic: Rect, s: &Section, slots: &[(Dim, Rect, bool)]) {
    let t = Tokens::get();
    let field = |d: Dim| slots.iter().find(|x| x.0 == d).map(|x| (x.1, x.2));
    let y_of = |d: Dim| field(d).map(|(r, _)| r.center().y);
    let ink = |d: Dim| {
        let hot = field(d).is_some_and(|(_, h)| h);
        if hot { Stroke::new(1.6, t.form_primary) } else { Stroke::new(1.0, t.form_dim) }
    };
    // A leader from a dimension's point to its field's left edge.
    let leader = |d: Dim, from: Pos2| {
        if let Some((r, _)) = field(d) {
            let to = pos2(r.left() - 3.0, r.center().y);
            let st = ink(d);
            p.line_segment([from, to], Stroke::new(st.width.min(1.2), st.color));
            p.circle_filled(from, 1.8, st.color);
        }
    };
    // Across: the axis, the widest half width, the material's sides; the vertical dimensions sit
    // right of the material, before the fields.
    // Leave three separate depth lanes inside the picture even on a narrow form.
    let cx = pic.left() + pic.width() * 0.40;
    let wide = pic.width() * 0.20;
    let (left, right) = (pic.left() + pic.width() * 0.04, pic.left() + pic.width() * 0.68);
    // A far seat's diameter is dimensioned under the block, as the near seat's is over it.
    let bottom = y_of(Dim::FarDiameter).map_or(pic.bottom() - 3.0, |y| y - 14.0).min(pic.bottom() - 3.0);
    let top_r = wide;
    let bore_r = if s.kind == 0 { wide * 0.55 } else { wide * s.ratio };
    // The far seat (#17908): its rim on the bottom face, and where it meets the bore.
    let far_r = (bore_r / s.far_ratio.max(0.3)).min(wide * 1.1);
    let far_step = match s.far {
        1 => y_of(Dim::FarDepth).map_or(bottom - 16.0, |y| y - 9.0).min(bottom - 12.0),
        2 => bottom - ((far_r - bore_r) / s.far_half.tan().max(0.2)).clamp(6.0, 28.0),
        _ => bottom,
    };
    // Down: the top face, the counterbore's floor or the countersink's end, the bore's bottom.
    let top = y_of(Dim::TopDiameter).map_or(pic.top() + 14.0, |y| y + 14.0);
    let tip_h = if s.angled { (bore_r / s.tip_half.tan().max(0.2)).clamp(4.0, 16.0) } else { 0.0 };
    let cone_h = ((top_r - bore_r) / s.cs_half.tan().max(0.2)).clamp(6.0, 28.0);
    let hc_h = if s.kind == 2 && s.head_clearance > 0.0 {
        let max_hc = (bottom - top - tip_h - cone_h - 16.0).max(0.0);
        (top_r * 2.0 * s.head_clearance).clamp(4.0, 18.0).min(max_hc)
    } else {
        0.0
    };
    let cs_top = top + hc_h;
    let step = match s.kind {
        1 => y_of(Dim::CbDepth).map_or(top + 16.0, |y| y + 9.0).max(top + 12.0),
        2 => cs_top + cone_h,
        _ => top,
    };
    let shoulder = if s.through {
        bottom + 1.0
    } else {
        let mut y = step + 18.0;
        for d in [Dim::Depth, Dim::ThreadDepth, Dim::Diameter] {
            if let Some(v) = y_of(d) {
                y = y.max(v + 10.0);
            }
        }
        if let Some(v) = y_of(Dim::TipAngle) {
            y = y.max(v - tip_h - 2.0);
        }
        y.min(bottom - tip_h - 10.0).max(step + 8.0)
    };
    // The material, cut: hatched, with the hole's room cleared out of it.
    let block = Rect::from_min_max(pos2(left, top), pos2(right, bottom));
    p.rect_filled(block, 0.0, t.form_dim.gamma_multiply(0.16));
    hatch(p, block, Stroke::new(0.8, t.form_dim.gamma_multiply(0.45)));
    // The right half of the hole's outline, top to bottom (half widths), then mirrored.
    let mut half: Vec<(f32, f32)> = match s.kind {
        1 => vec![(top_r, top), (top_r, step), (bore_r, step), (bore_r, shoulder)],
        2 if hc_h > 0.0 => vec![(top_r, top), (top_r, cs_top), (bore_r, step), (bore_r, shoulder)],
        2 => vec![(top_r, top), (bore_r, step), (bore_r, shoulder)],
        _ => vec![(bore_r, top), (bore_r, shoulder)],
    };
    if s.through
        && let Some(last) = half.last_mut()
    {
        last.1 = if s.far == 0 { bottom + 1.0 } else { far_step };
    }
    match s.far {
        1 => half.extend([(far_r, far_step), (far_r, bottom + 1.0)]),
        2 => half.push((far_r, bottom + 1.0)),
        _ => {}
    }
    // Where the bore ends at the bottom: the block's face, or the far seat's floor or cone.
    let bore_end = if s.through { far_step } else { shoulder };
    let clear = t.dialog_body;
    for w in half.windows(2) {
        let &[(a, ya), (b, yb)] = w else { continue };
        if yb > ya {
            p.add(Shape::convex_polygon(vec![pos2(cx - a, ya), pos2(cx + a, ya), pos2(cx + b, yb), pos2(cx - b, yb)], clear, Stroke::NONE));
        }
    }
    let apex = pos2(cx, shoulder + tip_h);
    if s.angled && !s.through {
        p.add(Shape::convex_polygon(vec![pos2(cx - bore_r, shoulder), pos2(cx + bore_r, shoulder), apex], clear, Stroke::NONE));
    }
    // A tapped hole's thread: thin lines at the thread's major diameter, in the material.
    let thread_start = step + 2.0;
    let thread_end = thread_start + ((if s.through { bore_end } else { shoulder - 3.0 }) - thread_start).max(0.0) * s.thread_fraction;
    if s.tapped {
        let r = bore_r * 1.22;
        for x in [cx - r, cx + r] {
            p.line_segment([pos2(x, thread_start), pos2(x, thread_end)], Stroke::new(1.0, t.form_ink));
        }
        p.line_segment([pos2(cx - r, thread_end), pos2(cx - bore_r, thread_end)], Stroke::new(1.0, t.form_ink));
        p.line_segment([pos2(cx + bore_r, thread_end), pos2(cx + r, thread_end)], Stroke::new(1.0, t.form_ink));
    }
    // A clearance hole's bolt: its shank, dashed, down through the bore.
    if s.clearance {
        let r = bore_r * 0.78;
        let end = if s.through { bottom + 1.0 } else { shoulder };
        for x in [cx - r, cx + r] {
            p.extend(Shape::dashed_line(&[pos2(x, top - 6.0), pos2(x, end)], Stroke::new(1.0, t.form_ink), 3.0, 2.0));
        }
    }
    // Outlines: the block's top and sides, the hole's walls and bottom.
    let edge = Stroke::new(1.4, t.form_ink);
    let wall = |sign: f32| -> Vec<Pos2> { half.iter().map(|(w, y)| pos2(cx + sign * w, *y)).collect() };
    let opening = half.first().map_or(bore_r, |x| x.0);
    p.add(Shape::line(vec![pos2(left, bottom), pos2(left, top), pos2(cx - opening, top)], edge));
    p.add(Shape::line(vec![pos2(cx + opening, top), pos2(right, top), pos2(right, bottom)], edge));
    p.add(Shape::line(wall(-1.0), edge));
    p.add(Shape::line(wall(1.0), edge));
    if s.through {
        let exit = half.last().map_or(bore_r, |x| x.0);
        p.line_segment([pos2(left, bottom), pos2(cx - exit, bottom)], edge);
        p.line_segment([pos2(cx + exit, bottom), pos2(right, bottom)], edge);
    } else {
        p.line_segment([pos2(left, bottom), pos2(right, bottom)], edge);
        if s.angled {
            p.add(Shape::line(vec![pos2(cx - bore_r, shoulder), apex, pos2(cx + bore_r, shoulder)], edge));
        } else {
            p.line_segment([pos2(cx - bore_r, shoulder), pos2(cx + bore_r, shoulder)], edge);
        }
    }
    // To an object: the face it stops at, dashed across the bottom of the hole.
    if s.to_object {
        let y = shoulder + tip_h + 3.0;
        p.add(Shape::dashed_line(&[pos2(left - 2.0, y), pos2(right + 2.0, y)], Stroke::new(1.2, t.form_primary), 4.0, 3.0));
    }
    // The hole's axis.
    p.add(Shape::dashed_line(&[pos2(cx, top - 6.0), pos2(cx, (shoulder + tip_h + 6.0).min(pic.bottom()))], Stroke::new(0.8, t.form_dim), 6.0, 3.0));

    // Dimensions, each lined up with its field.
    let thin = |d: Dim| {
        let st = ink(d);
        Stroke::new(0.8, st.color)
    };
    if let Some(y) = y_of(Dim::TopDiameter) {
        let (a, b) = (pos2(cx - top_r, y), pos2(cx + top_r, y));
        p.line_segment([pos2(a.x, top - 2.0), pos2(a.x, y - 3.0)], thin(Dim::TopDiameter));
        p.line_segment([pos2(b.x, top - 2.0), pos2(b.x, y - 3.0)], thin(Dim::TopDiameter));
        dimension(p, a, b, ink(Dim::TopDiameter));
        leader(Dim::TopDiameter, b);
    }
    // Depths stand right of the material: the counterbore's nearer, the hole's farther out.
    let mut x = right + pic.width() * 0.07;
    if let Some(y) = y_of(Dim::CbDepth) {
        p.line_segment([pos2(cx + top_r, step), pos2(x + 3.0, step)], thin(Dim::CbDepth));
        p.line_segment([pos2(right, top), pos2(x + 3.0, top)], thin(Dim::CbDepth));
        dimension(p, pos2(x, top), pos2(x, step), ink(Dim::CbDepth));
        leader(Dim::CbDepth, pos2(x, y.clamp(top + 2.0, step - 2.0)));
        x += pic.width() * 0.10;
    }
    if let Some(y) = y_of(Dim::ThreadDepth) {
        p.line_segment([pos2(cx + bore_r * 1.22, thread_start), pos2(x + 3.0, thread_start)], thin(Dim::ThreadDepth));
        p.line_segment([pos2(cx + bore_r * 1.22, thread_end), pos2(x + 3.0, thread_end)], thin(Dim::ThreadDepth));
        dimension(p, pos2(x, thread_start), pos2(x, thread_end), ink(Dim::ThreadDepth));
        leader(Dim::ThreadDepth, pos2(x, y.clamp(thread_start, thread_end.max(thread_start))));
        x += pic.width() * 0.10;
    }
    if let Some(y) = y_of(Dim::Depth) {
        p.line_segment([pos2(cx + bore_r, shoulder), pos2(x + 3.0, shoulder)], thin(Dim::Depth));
        p.line_segment([pos2(right, top), pos2(x + 3.0, top)], thin(Dim::Depth));
        dimension(p, pos2(x, top), pos2(x, shoulder), ink(Dim::Depth));
        leader(Dim::Depth, pos2(x, y.clamp(top + 2.0, shoulder - 2.0)));
    }
    if let Some(y) = y_of(Dim::CsAngle) {
        // About the point where the countersink's sides meet, between them.
        let k = s.cs_half.tan().max(0.2);
        let meet = pos2(cx, cs_top + top_r / k);
        let r = (meet.y - cs_top) * 0.7;
        let up = -std::f32::consts::FRAC_PI_2;
        let mid = angle_arc(p, meet, r, up - s.cs_half, up + s.cs_half, ink(Dim::CsAngle));
        let end = meet + vec2((up + s.cs_half).cos(), (up + s.cs_half).sin()) * r;
        leader(Dim::CsAngle, if (end.y - y).abs() < (mid.y - y).abs() { end } else { mid });
    }
    if let Some(y) = y_of(Dim::Diameter) {
        let lo = if s.kind == 0 { top + 3.0 } else { step + 3.0 };
        let hi = bore_end - 3.0;
        let y = if hi > lo { y.clamp(lo, hi) } else { (lo + hi) / 2.0 };
        let (a, b) = (pos2(cx - bore_r, y), pos2(cx + bore_r, y));
        dimension(p, a, b, ink(Dim::Diameter));
        leader(Dim::Diameter, b);
    }
    if y_of(Dim::TipAngle).is_some() && s.angled && !s.through {
        // Most of the way along the tip's sides, so the arc spans them where they are clear.
        let r = (bore_r.hypot(tip_h) * 0.8).max(6.0);
        let up = -std::f32::consts::FRAC_PI_2;
        angle_arc(p, apex, r, up - s.tip_half, up + s.tip_half, ink(Dim::TipAngle));
        leader(Dim::TipAngle, apex + vec2((up + s.tip_half).cos(), (up + s.tip_half).sin()) * r);
    }
    // The far seat's sizes (#17908), mirroring the near seat's: its depth right of the material,
    // its angle between the cone's sides, its diameter under the block.
    if let Some(y) = y_of(Dim::FarDepth) {
        p.line_segment([pos2(cx + far_r, far_step), pos2(x + 3.0, far_step)], thin(Dim::FarDepth));
        p.line_segment([pos2(right, bottom), pos2(x + 3.0, bottom)], thin(Dim::FarDepth));
        dimension(p, pos2(x, far_step), pos2(x, bottom), ink(Dim::FarDepth));
        leader(Dim::FarDepth, pos2(x, y.clamp(far_step + 2.0, bottom - 2.0)));
    }
    if let Some(y) = y_of(Dim::FarAngle) {
        // About the point where the far countersink's sides meet, opening down.
        let k = s.far_half.tan().max(0.2);
        let meet = pos2(cx, bottom - far_r / k);
        let r = (bottom - meet.y) * 0.7;
        let down = std::f32::consts::FRAC_PI_2;
        let mid = angle_arc(p, meet, r, down - s.far_half, down + s.far_half, ink(Dim::FarAngle));
        let end = meet + vec2((down - s.far_half).cos(), (down - s.far_half).sin()) * r;
        leader(Dim::FarAngle, if (end.y - y).abs() < (mid.y - y).abs() { end } else { mid });
    }
    if let Some(y) = y_of(Dim::FarDiameter) {
        let (a, b) = (pos2(cx - far_r, y), pos2(cx + far_r, y));
        p.line_segment([pos2(a.x, bottom + 2.0), pos2(a.x, y + 3.0)], thin(Dim::FarDiameter));
        p.line_segment([pos2(b.x, bottom + 2.0), pos2(b.x, y + 3.0)], thin(Dim::FarDiameter));
        dimension(p, a, b, ink(Dim::FarDiameter));
        leader(Dim::FarDiameter, b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recessed_drill_point_total_depth_dimension_is_outside_partial_tapping() {
        for kind in [1, 2] {
            for width in [80.0, 120.0] {
                for fraction in [0.05, 0.5] {
                    let ctx = crate::fonts::test_context();
                    let pic = Rect::from_min_size(pos2(10.0, 10.0), vec2(width, 200.0));
                    let section = Section {
                        kind,
                        through: false,
                        to_object: false,
                        angled: false,
                        tapped: true,
                        clearance: false,
                        thread_fraction: fraction,
                        ratio: 0.5,
                        head_clearance: 0.0,
                        cs_half: std::f32::consts::FRAC_PI_4,
                        tip_half: 1.03,
                        far: 0,
                        far_ratio: 0.55,
                        far_half: std::f32::consts::FRAC_PI_4,
                    };
                    let slots = [
                        (Dim::TopDiameter, 25.0),
                        (if kind == 1 { Dim::CbDepth } else { Dim::CsAngle }, 60.0),
                        (Dim::Depth, 105.0),
                        (Dim::ThreadDepth, 145.0),
                    ]
                    .map(|(dim, y)| (dim, Rect::from_min_size(pos2(150.0, y), vec2(100.0, 20.0)), false));
                    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| paint(ui.painter(), pic, &section, &slots));
                    output.textures_delta.clear();
                    let mut dimensions: Vec<_> = output
                        .shapes
                        .iter()
                        .filter_map(|clipped| match &clipped.shape {
                            Shape::LineSegment { points, stroke }
                                if (stroke.width - 1.0).abs() < 1e-4
                                    && (points[0].x - points[1].x).abs() < 1e-4
                                    && points[0].x > pic.left() + width * 0.68
                                    && (points[0].y - points[1].y).abs() > 0.5 =>
                            {
                                Some((points[0].x, (points[0].y - points[1].y).abs()))
                            }
                            _ => None,
                        })
                        .collect();
                    assert!(dimensions.len() >= 2, "both total and partial depths must be drawn");
                    dimensions.sort_by(|a, b| b.1.total_cmp(&a.1));
                    let total = dimensions[0];
                    assert!(dimensions.iter().skip(1).all(|shorter| total.0 > shorter.0), "longest drill depth must be outside: {dimensions:?}");
                }
            }
        }
    }

    #[test]
    fn tapped_section_uses_the_current_nominal_size_and_pitch() {
        let mut opts = HoleOpts { tapped: true, thread: "M8".into(), ..HoleOpts::default() };
        let stale_diameter = |_: &str, _: ValueKind| Some(4.0);
        assert_eq!(bore_diameter(&solidcraft_engine::doc::Document::new("preview"), "4 mm", &opts, &stale_diameter), Some(6.8));
        opts.thread = "M8x1.2".into();
        assert_eq!(bore_diameter(&solidcraft_engine::doc::Document::new("preview"), "4 mm", &opts, &stale_diameter), Some(6.8));
        // ISO 2306:1972 drills G 1/4 at 11.8 mm (table 5) and Rp 1/4 at 11.5 mm (table 6).
        for (designation, drill) in [("G 1/4", 11.8), ("Rp 1/4", 11.5), ("1/4-20 UNC", 5.1054)] {
            opts.thread = designation.into();
            assert_eq!(
                bore_diameter(&solidcraft_engine::doc::Document::new("preview"), "4 mm", &opts, &stale_diameter),
                Some(drill),
                "{designation}"
            );
        }
        opts.thread = "invalid".into();
        assert_eq!(bore_diameter(&solidcraft_engine::doc::Document::new("preview"), "4 mm", &opts, &stale_diameter), None);
        opts.tapped = false;
        assert_eq!(bore_diameter(&solidcraft_engine::doc::Document::new("preview"), "4 mm", &opts, &stale_diameter), Some(4.0));
    }

    /// A clearance counterbore's head fills the counterbore with the command's own numbers, and
    /// a bolt size the head's standard lacks is said in words instead of filling anything.
    #[test]
    fn screw_head_fills_the_counterbore_or_says_the_size_is_missing() {
        // The message is looked up in the catalogs, which only an app installs otherwise.
        crate::i18n::install();
        let mut opts = HoleOpts { clearance: true, clearance_size: "M4".into(), ..HoleOpts::default() };
        assert_eq!((head_counterbore_texts(&opts), head_problem(&opts)), (None, None), "no head, nothing to fill");
        opts.head = 1;
        assert_eq!(head_counterbore_texts(&opts), Some(("8 mm".to_string(), "4.5 mm".to_string())));
        assert_eq!(head_problem(&opts), None);
        opts.head = 2;
        opts.clearance_size = "M14".into();
        assert_eq!(head_counterbore_texts(&opts), None);
        let problem = head_problem(&opts).unwrap_or_default();
        assert!(problem.contains("ISO 7380-1") && problem.contains("M14"), "{problem}");
    }

    /// #17728: a countersunk head fills a countersink (Ø and 90°), and each Hole Type sees only
    /// its own heads: a countersunk head gives a counterbore nothing, a socket head a countersink.
    #[test]
    fn countersunk_head_fills_the_countersink_only() {
        crate::i18n::install();
        let countersunk = SCREW_HEADS.iter().position(|h| h.1 == Some("ISO 10642")).unwrap();
        let mut opts = HoleOpts { clearance: true, clearance_size: "M6".into(), head: countersunk, ..HoleOpts::default() };
        assert_eq!(head_texts(&opts, 2), Some(("14.44 mm".to_string(), "90 deg".to_string())));
        assert_eq!((head_counterbore_texts(&opts), head_problem(&opts)), (None, None), "not a counterbore's head");
        opts.clearance_size = "M1.6".into();
        assert_eq!(head_texts(&opts, 2), None);
        let problem = head_problem_for(&opts, 2).unwrap_or_default();
        assert!(problem.contains("ISO 10642") && problem.contains("M1.6"), "{problem}");
        opts.head = 1;
        assert_eq!((head_texts(&opts, 2), head_problem_for(&opts, 2)), (None, None), "a socket head gives a countersink nothing");
    }

    #[test]
    fn new_clearance_counterbore_follows_the_bolt_size() {
        crate::i18n::install();
        let app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        let mut form = crate::dialogs::Dialog::for_command(&app, "solid.hole").unwrap().kind;
        let ctx = crate::fonts::test_context();
        let mut counterbore_for = |size: &str| {
            let Kind::Hole { kind, opts, cb_diameter, cb_depth, .. } = &mut form else { panic!("expected Hole") };
            *kind = 1;
            opts.clearance = true;
            opts.clearance_size = size.into();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| head_row(ui, opts, *kind, cb_diameter, cb_depth));
            output.textures_delta.clear();
            (cb_diameter.clone(), cb_depth.clone())
        };
        assert_eq!(counterbore_for("M3"), ("6.5 mm".to_string(), "3.5 mm".to_string()));
        assert_eq!(counterbore_for("M5"), ("9.5 mm".to_string(), "5.5 mm".to_string()));
    }

    #[test]
    fn clearance_section_uses_the_table_or_the_typed_diameter() {
        let mut opts = HoleOpts { clearance: true, clearance_size: "M4".into(), ..HoleOpts::default() };
        let stale_diameter = |_: &str, _: ValueKind| Some(9.0);
        assert_eq!(bore_diameter(&solidcraft_engine::doc::Document::new("preview"), "9 mm", &opts, &stale_diameter), Some(4.5), "M4 normal fit");
        opts.clearance_fit = 0;
        assert_eq!(bore_diameter(&solidcraft_engine::doc::Document::new("preview"), "9 mm", &opts, &stale_diameter), Some(4.3), "M4 close fit");
        opts.clearance_fit = 2;
        assert_eq!(bore_diameter(&solidcraft_engine::doc::Document::new("preview"), "9 mm", &opts, &stale_diameter), Some(4.8), "M4 loose fit");
        opts.clearance_size = "M64".into();
        assert_eq!(bore_diameter(&solidcraft_engine::doc::Document::new("preview"), "9 mm", &opts, &stale_diameter), Some(74.0));
        opts.clearance_size = "M7".into();
        assert_eq!(bore_diameter(&solidcraft_engine::doc::Document::new("preview"), "9 mm", &opts, &stale_diameter), None, "no M7 in ISO 273");
        opts.clearance_size = "M4".into();
        opts.clearance_diameter = Some("4.6 mm".into());
        let typed = |e: &str, _: ValueKind| if e == "4.6 mm" { Some(4.6) } else { None };
        assert_eq!(bore_diameter(&solidcraft_engine::doc::Document::new("preview"), "9 mm", &opts, &typed), Some(4.6), "a typed diameter wins");
        opts.clearance = false;
        assert_eq!(bore_diameter(&solidcraft_engine::doc::Document::new("preview"), "9 mm", &opts, &stale_diameter), Some(9.0));
    }

    #[test]
    fn partial_tapping_has_an_independent_dimension_for_every_extent() {
        for kind in 0..=2 {
            for through in [false, true] {
                let mut opts = HoleOpts { tapped: true, thread_full_depth: false, all: through, ..HoleOpts::default() };
                for to_object in [false, true] {
                    let labels: Vec<_> = dims(kind, &opts, to_object).into_iter().map(|d| d.label(kind)).collect();
                    assert!(labels.contains(&"Thread depth"), "partial tapping needs its own dimension: {labels:?}");
                }
                opts.thread_full_depth = true;
                assert!(!dims(kind, &opts, false).into_iter().any(|d| d.label(kind) == "Thread depth"));
                opts.thread_full_depth = false;
                opts.tapped = false;
                assert!(!dims(kind, &opts, false).into_iter().any(|d| d.label(kind) == "Thread depth"));
            }
        }
    }

    #[test]
    fn every_dropdown_option_previews_a_different_hole() {
        let app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        let form = crate::dialogs::Dialog::for_command(&app, "solid.hole").unwrap().kind;
        let ctx = crate::fonts::test_context();
        let drawn = |choice: Choice| {
            let mut size = egui::Vec2::ZERO;
            let mut output = ctx.run_ui(Default::default(), |ui| {
                let before = ui.min_rect();
                preview(&solidcraft_engine::doc::Document::new("preview"), ui, &form, false, choice, &|_, _| Some(10.0));
                size = ui.min_rect().size() - before.size();
            });
            // egui hands back a texture delta this test never uploads; epaint panics when one is
            // dropped unapplied.
            output.textures_delta.clear();
            assert!(size.x > 0.0 && size.y > 0.0, "{choice:?} drew nothing");
            output.shapes.into_iter().map(|c| c.shape).collect::<Vec<_>>()
        };
        for options in [
            vec![Choice::Extents(0), Choice::Extents(1), Choice::Extents(2)],
            vec![Choice::Type(0), Choice::Type(1), Choice::Type(2)],
            vec![Choice::Tap(0), Choice::Tap(1), Choice::Tap(2)],
            vec![Choice::Angled(false), Choice::Angled(true)],
        ] {
            let pictures: Vec<_> = options.iter().map(|c| drawn(*c)).collect();
            for (i, a) in pictures.iter().enumerate() {
                for (j, b) in pictures.iter().enumerate().skip(i + 1) {
                    assert_ne!(a, b, "{:?} and {:?} preview the same picture", options[i], options[j]);
                }
            }
        }
    }

    #[test]
    fn partial_tapping_fields_do_not_overlap_on_narrow_forms() {
        for width in [220.0, 280.0, 360.0] {
            let ctx = crate::fonts::test_context();
            let app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
            let mut kind = crate::dialogs::Dialog::for_command(&app, "solid.hole").unwrap().kind;
            if let Kind::Hole { kind, opts, .. } = &mut kind {
                *kind = 1;
                opts.tapped = true;
                opts.thread_full_depth = false;
            }
            for _ in 0..3 {
                let mut output = ctx.run_ui(
                    egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width + 20.0, 700.0))), ..Default::default() },
                    |ui| {
                        ui.set_width(width);
                        crate::ui_kit::scope(ui, |ui| {
                            rows(&solidcraft_engine::doc::Document::new("preview"), ui, &mut kind, false, &|_, _| Some(10.0))
                        });
                    },
                );
                output.textures_delta.clear();
            }
            let figure = crate::scenario::rect_of("dialog:figure:hole section").unwrap();
            let picture = crate::scenario::rect_of("dialog:figure_picture:hole section").unwrap();
            let mut previous_bottom = figure.top();
            assert!(!dims(1, &HoleOpts { tapped: true, ..HoleOpts::default() }, false).contains(&Dim::Diameter));
            for label in ["Counterbore Ø", "Counterbore depth", "Depth", "Thread depth"] {
                let field = crate::scenario::rect_of(&format!("dialog:widget:{label}")).unwrap();
                assert!(figure.contains_rect(field), "{label} is outside the {width} pt form: {field:?}");
                assert!(field.left() > picture.right() && field.top() >= previous_bottom, "{label} overlaps another element: {field:?}");
                previous_bottom = field.bottom();
            }
        }
    }

    fn opts(all: bool, angled: bool) -> HoleOpts {
        HoleOpts { all, angled, ..HoleOpts::default() }
    }

    #[test]
    fn the_sizes_follow_the_options() {
        use Dim::*;
        assert_eq!(dims(0, &opts(false, true), false), vec![Depth, Diameter, TipAngle]);
        assert_eq!(dims(0, &opts(false, false), false), vec![Depth, Diameter]);
        assert_eq!(dims(0, &opts(true, true), false), vec![Diameter], "through all: no depth, no tip");
        assert_eq!(dims(0, &opts(false, true), true), vec![Diameter, TipAngle], "to an object: no depth");
        assert_eq!(dims(1, &opts(false, false), false), vec![TopDiameter, CbDepth, Depth, Diameter]);
        assert_eq!(dims(2, &opts(true, false), false), vec![TopDiameter, CsAngle, Diameter]);
        let tapped = HoleOpts { tapped: true, ..opts(false, true) };
        assert_eq!(dims(0, &tapped, false), vec![Depth, TipAngle], "tapped: the thread sets the diameter");
        let clearance = HoleOpts { clearance: true, ..opts(false, true) };
        assert_eq!(dims(0, &clearance, false), vec![Depth, TipAngle], "clearance: the bolt size sets the diameter");
        assert_eq!(dims(1, &clearance, false), vec![TopDiameter, CbDepth, Depth, TipAngle]);
        assert_eq!(TopDiameter.label(1), "Counterbore Ø");
        assert_eq!(TopDiameter.label(2), "Countersink Ø");
    }

    #[test]
    fn countersink_head_clearance_draws_cylindrical_pocket_above_cone() {
        let ctx = crate::fonts::test_context();
        let pic = Rect::from_min_size(pos2(10.0, 10.0), vec2(120.0, 200.0));
        let make = |hc: f32| Section {
            kind: 2,
            through: false,
            to_object: false,
            angled: false,
            tapped: false,
            clearance: false,
            thread_fraction: 1.0,
            ratio: 0.5,
            head_clearance: hc,
            cs_half: std::f32::consts::FRAC_PI_4,
            tip_half: 1.03,
            far: 0,
            far_ratio: 0.55,
            far_half: std::f32::consts::FRAC_PI_4,
        };
        let draw = |hc: f32| {
            let s = make(hc);
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| paint(ui.painter(), pic, &s, &[]));
            out.textures_delta.clear();
            out.shapes.into_iter().map(|c| c.shape).collect::<Vec<_>>()
        };
        assert_ne!(draw(0.0), draw(0.25), "head clearance draws a cylindrical access pocket above the cone");
    }
}
