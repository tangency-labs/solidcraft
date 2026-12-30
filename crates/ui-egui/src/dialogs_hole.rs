//! The Hole dialog's section (#2171): a cut through the hole as its options make it (simple,
//! counterbore or countersink; to a depth, to an object or through all; a flat or an angled
//! tip; tapped), with each size typed in a field beside the dimension it sets. The picture is
//! schematic: its widths follow the diameters loosely, its heights line up with the fields.
//! Hovering a field, or typing in it, lights its dimension.

use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{HoleOpts, Kind};
use crate::tool_form::{Accessory, Field};
#[cfg(test)]
use crate::ui_kit::hole_figure::paint;
use cad_geom::det::DetMath;
#[cfg(test)]
use egui::{Pos2, Rect, Shape, pos2, vec2};
use solidcraft_engine::doc::expr::Kind as ValueKind;
pub(crate) use solidcraft_ui_intent::form::HoleDimension as Dim;
use solidcraft_ui_intent::form::{HoleSection as Section, Quantity};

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

/// Whether the head sized the recess `diameter` shows, as the hole's record or a preset says
/// (#36051, [`crate::dialogs::HoleOpts::recess_record`]), for the bolt size and head shown.
pub(crate) fn head_sized_record(opts: &HoleOpts, diameter: &str) -> bool {
    opts.recess_record.as_ref().is_some_and(|r| r.3 && (r.0.as_str(), r.1, r.2.as_str()) == (opts.clearance_size.trim(), opts.head, diameter.trim()))
}

/// The `head_gap` a head-sized recess of Hole Type `kind` (1 counterbore, 2 countersink) is the
/// head's with, its diameter `text` a plain length (one naming a parameter: none, it goes as
/// typed and follows it): the default gap moved by half the difference to the head's default.
pub(crate) fn head_gap_of(doc: &solidcraft_engine::doc::Document, opts: &HoleOpts, kind: usize, text: &str) -> Option<f64> {
    if !solidcraft_engine::doc::expr::references(text).is_empty() {
        return None;
    }
    let w = crate::length_input::eval(doc, text, ValueKind::Length).ok()?;
    let standard = head_for(opts, kind)?;
    let d = match kind {
        2 => solidcraft_engine::cmd::head_countersink(standard, &opts.clearance_size)?,
        _ => solidcraft_engine::cmd::head_counterbore(standard, &opts.clearance_size)?.0,
    };
    let gap = solidcraft_engine::cmd::HEAD_GAP_MM + (w - d) / 2.0;
    Some((gap * 1e6).round() / 1e6).filter(|g| g.is_finite() && *g >= 0.0)
}

/// The head's diameter (mm) for the options' bolt size, as the command writes it into a recess
/// sized with a gap parameter: the default recess less the default gap each side.
fn head_dk(opts: &HoleOpts, kind: usize) -> Option<f64> {
    let standard = head_for(opts, kind)?;
    let d = match kind {
        2 => solidcraft_engine::cmd::head_countersink(standard, &opts.clearance_size)?,
        _ => solidcraft_engine::cmd::head_counterbore(standard, &opts.clearance_size)?.0,
    };
    Some(d - 2.0 * solidcraft_engine::cmd::HEAD_GAP_MM)
}

/// The gap expression of a recess diameter `text` the command wrote for a `head_gap` given as a
/// parameter (#36051): `{dk} mm + 2 * ({gap})` with this head's `dk`, else none. None too while the
/// gap comes to a size the command takes none of (0 to `dk`): the recess then goes as typed.
pub(crate) fn head_gap_formula(doc: &solidcraft_engine::doc::Document, opts: &HoleOpts, kind: usize, text: &str) -> Option<String> {
    let (written, rest) = text.trim().split_once(" mm + 2 * (")?;
    let inner = rest.strip_suffix(')')?.trim();
    let dk = head_dk(opts, kind).filter(|dk| written.trim().parse::<f64>().is_ok_and(|a| (a - dk).abs() <= 1e-6))?;
    let gap = length_as_cut(doc, inner)?;
    (0.0..=dk).contains(&gap).then(|| inner.to_string())
}

/// Whether counterbore depth `text` is the one the command wrote with the gap expression `gap`:
/// `{k} mm + ({gap})`, `k` the head's height.
pub(crate) fn head_gap_depth(opts: &HoleOpts, text: &str, gap: &str) -> bool {
    let Some(standard) = head_for(opts, 1) else { return false };
    let Some((_, h)) = solidcraft_engine::cmd::head_counterbore(standard, &opts.clearance_size) else { return false };
    let Some((k, rest)) = text.trim().split_once(" mm + (") else { return false };
    rest.strip_suffix(')').is_some_and(|g| g.trim() == gap)
        && k.trim().parse::<f64>().is_ok_and(|k| (k - (h - solidcraft_engine::cmd::HEAD_GAP_MM)).abs() <= 1e-6)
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

/// Each recess shape, screw head and bolt size retains its own entered dimensions.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RecessDrafts {
    active: Option<(usize, usize, String)>,
    selected: std::collections::BTreeMap<usize, usize>,
    values: std::collections::BTreeMap<(usize, usize, String), (String, String)>,
}

impl RecessDrafts {
    fn remember(&mut self, kind: usize, top: &str, second: &str) {
        let Some(key) = self.active.as_ref().filter(|key| key.0 == kind) else {
            return;
        };
        if let Some((old_top, old_second)) = self.values.get_mut(key) {
            if old_top != top {
                *old_top = top.to_owned();
            }
            if old_second != second {
                *old_second = second.to_owned();
            }
        } else {
            self.values.insert(key.clone(), (top.to_owned(), second.to_owned()));
        }
    }
}

/// Hole Type switched from `from` to `to`, Counterbore (1) and Countersink (2): both size the
/// recess by its top diameter, so the one typed for `from` (`from_top`) goes to `to_top` (owner,
/// 2026-12-17). One still at its type's default (`from_default`), or as a screw head filled it,
/// was not typed and leaves `to`'s own value. With a Clearance tap the Head row keeps each type's
/// diameter aside and puts it back on return; the carried one replaces it there too, so a later
/// visit shows the diameter typed last, not the one typed before. Depth and angle stay apart.
pub(crate) fn carry_top_diameter(
    opts: &mut HoleOpts,
    from: usize,
    to: usize,
    from_top: &str,
    from_default: &str,
    to_top: &mut String,
    to_second: &str,
) {
    let head_filled = head_texts(opts, from).is_some_and(|(d, _)| d == from_top);
    if from == to || from_top == from_default || head_filled {
        return;
    }
    to_top.clear();
    to_top.push_str(from_top);
    let head = opts.recess_drafts.selected.get(&to).copied().unwrap_or(0);
    let key = (to, head, if head == 0 { String::new() } else { opts.clearance_size.trim().to_owned() });
    let second = opts.recess_drafts.values.get(&key).map_or_else(|| to_second.to_owned(), |v| v.1.clone());
    opts.recess_drafts.values.insert(key, (from_top.to_owned(), second));
}

/// A clearance recess's Head row, for a hole of Hole Type `kind`: a counterbore lists the cap
/// screw heads it seats (ISO 4762 socket head, ISO 7380-1 button head), a countersink the
/// countersunk head (ISO 10642). A new head or bolt size fills the recess's fields (`top`, the
/// diameter, and `second`, the counterbore's depth or the countersink's angle) with the head's and
/// its gap, which stay editable; OK then sends `head`, and a field only when it was changed. A head
/// of the other Hole Type (chosen before the type changed) counts as none.
pub(crate) fn head_row(host: &mut impl ToolBody, opts: &mut HoleOpts, kind: usize, top: &mut String, second: &mut String) {
    // The heads this Hole Type lists, by their place in `SCREW_HEADS`: None first.
    let listed: Vec<usize> =
        (0..SCREW_HEADS.len()).filter(|i| SCREW_HEADS.get(*i).and_then(|h| h.1).is_none_or(|s| head_hole_kind(s) == kind)).collect();
    opts.recess_drafts.remember(kind, top, second);
    if opts.recess_drafts.active.as_ref().is_some_and(|active| active.0 != kind) {
        opts.head = opts.recess_drafts.selected.get(&kind).copied().unwrap_or(0);
    }
    if !listed.contains(&opts.head) {
        opts.head = 0;
    }
    let initial = opts.head;
    if initial == 0 && !opts.recess_drafts.selected.contains_key(&kind) {
        opts.recess_drafts.values.insert((kind, 0, String::new()), (top.clone(), second.clone()));
    }
    let labels: Vec<_> = listed.iter().filter_map(|i| SCREW_HEADS.get(*i).map(|h| h.0)).collect();
    let mut selected = listed.iter().position(|i| *i == opts.head).unwrap_or(0);
    render(host, [Field::choice("hole_screw_head", "ui.screw_head", &mut selected, &labels)]);
    opts.head = listed.get(selected).copied().unwrap_or(0);
    opts.recess_drafts.selected.insert(kind, opts.head);
    let active = (kind, opts.head, if opts.head == 0 { String::new() } else { opts.clearance_size.trim().to_owned() });
    if opts.recess_drafts.active.as_ref() != Some(&active) {
        if let Some((d, h)) = opts.recess_drafts.values.get(&active) {
            top.clone_from(d);
            second.clone_from(h);
            opts.head_filled = (opts.head != 0).then(|| (opts.head, active.2.clone()));
        }
        opts.recess_drafts.active = Some(active);
    }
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
        render(host, [Field::warning("screw_head_problem", &problem)]);
    }
}

/// The Clearance tap type's rows: the bolt size, the fit, and the hole's diameter, the table's
/// as an editable default (as the tap drill is for a tapped hole). A new size or fit goes back
/// to its own diameter. Returns whether Enter was accepted in the diameter field.
pub(crate) fn clearance_rows(host: &mut impl ToolBody, opts: &mut HoleOpts) -> bool {
    let mut sizes = solidcraft_engine::cmd::clearance_sizes();
    // A bolt parameter that comes to a size the table lacks (`M7`, #36051) shows that size, last,
    // until another is picked: OK refuses it, and the hole is never drilled at M1.6 unseen.
    if opts.clearance_follows.is_some() && !sizes.iter().any(|s| s.eq_ignore_ascii_case(opts.clearance_size.trim())) {
        sizes.push(opts.clearance_size.trim().to_string());
    }
    let labels: Vec<&str> = sizes.iter().map(String::as_str).collect();
    let before = (opts.clearance_size.clone(), opts.clearance_fit);
    let mut selected = sizes.iter().position(|s| s.eq_ignore_ascii_case(opts.clearance_size.trim())).unwrap_or(0);
    let fits: Vec<_> = CLEARANCE_FITS.iter().map(|f| f.0).collect();
    render(
        host,
        [
            Field::choice("hole_clearance_size", "Size", &mut selected, &labels),
            Field::choice("hole_clearance_fit", "ui.clearance_fit", &mut opts.clearance_fit, &fits),
        ],
    );
    if let Some(size) = sizes.get(selected) {
        opts.clearance_size.clone_from(size);
    }
    let current = (opts.clearance_size.clone(), opts.clearance_fit);
    if before != current {
        if let Some(diameter) = opts.clearance_diameter.take() {
            opts.clearance_drafts.insert(before, diameter);
        } else {
            opts.clearance_drafts.remove(&before);
        }
        opts.clearance_diameter = opts.clearance_drafts.get(&current).cloned();
    }
    let Some(d) = clearance_table_diameter(opts) else {
        return render(host, [Field::value("missing_size", "ui.clearance_diameter", tr!("thread.select_size"))]);
    };
    let default = format!("{d} mm");
    let fit = CLEARANCE_FITS.get(opts.clearance_fit).map_or("", |fit| solidcraft_ui_text::tr_by_id(fit.0));
    let tip = tr!("hole.clearance_tip", size = opts.clearance_size.as_str(), fit = fit, diameter = &d.to_string());
    let mut text = opts.clearance_diameter.clone().unwrap_or_else(|| default.clone());
    let previous = text.clone();
    let enter = render(host, [Field::text("clearance_diameter", "ui.clearance_diameter", &mut text, &default).with_help(&tip)]);
    if previous != text {
        opts.clearance_diameter = (!text.trim().is_empty() && text.trim() != default).then_some(text);
    }
    enter
}

/// The Far Side choices the Hole window offers, as indices into [`crate::dialogs::FAR_SEAT_LABELS`]:
/// a counterbore or countersink (#17908) for a hole that comes out of the part (Through All), a
/// recess (#37693) behind one of a set depth, and either for To Object, which may do both. The one
/// a hole has is offered too, such as the seat of a hole whose depth ends on its far face, so an
/// edit keeps it. The engine refuses one the hole can't have.
pub(crate) fn far_side_choices(opts: &HoleOpts, to_object: bool) -> Vec<usize> {
    let fits = |far: usize| match far {
        0 => true,
        3 => to_object || !opts.all,
        _ => to_object || opts.all,
    };
    (0..crate::dialogs::FAR_SEAT_LABELS.len()).filter(|far| fits(*far) || *far == opts.far).collect()
}

/// Whether the hole comes out of the part, or may: Through All, To Object, and one with a seat
/// there, such as a hole whose depth ends on its far face.
pub(crate) fn comes_out(opts: &HoleOpts, to_object: bool) -> bool {
    opts.all || to_object || matches!(opts.far, 1 | 2)
}

/// The Far Side row: what the hole has on the side opposite the one it enters by.
pub(crate) fn far_side_row(host: &mut impl ToolBody, opts: &mut HoleOpts, to_object: bool) {
    let choices = far_side_choices(opts, to_object);
    let labels: Vec<&str> = choices.iter().filter_map(|far| crate::dialogs::FAR_SEAT_LABELS.get(*far).copied()).collect();
    let mut chosen = choices.iter().position(|far| *far == opts.far).unwrap_or(0);
    render(host, [Field::choice("hole_far", "ui.hole_far_side", &mut chosen, &labels)]);
    opts.far = choices.get(chosen).copied().unwrap_or(0);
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
    // The far-side seat, where a hole that comes out of the part comes out (#17908), or the recess
    // behind a blind one (#37693), whose depth is the material it leaves.
    match opts.far {
        1 | 3 => v.extend([Dim::FarDepth, Dim::FarDiameter]),
        2 => v.extend([Dim::FarAngle, Dim::FarDiameter]),
        _ => {}
    }
    v
}

/// The print allowance the options drill the hole with (#36051), in mm, a bare number in the
/// design's unit as the command reads it: 0 for none, for one that does not evaluate, and on a
/// modelled thread, which takes none.
pub(crate) fn allowance_mm(doc: &solidcraft_engine::doc::Document, opts: &HoleOpts) -> f64 {
    let text = opts.allowance.trim();
    if text.is_empty() || (opts.tapped && opts.modeled) {
        return 0.0;
    }
    length_as_cut(doc, text).unwrap_or(0.0)
}

/// A length typed in the window, in mm, as the hole made from it reads it: a bare number in the
/// design's unit, on its own or beside a parameter (`gap + 0.01`, #36051).
fn length_as_cut(doc: &solidcraft_engine::doc::Document, text: &str) -> Option<f64> {
    let text = crate::length_input::expression(doc, text, ValueKind::Length);
    solidcraft_engine::doc::Document::eval_as_features(&doc.evaluation_values(), &text, ValueKind::Length).ok().filter(|v| v.is_finite())
}

/// The counterbore's or countersink's diameter of Hole Type `kind` as it is cut, `top` as typed:
/// one the screw head sized grows by the allowance with the hole (#36051), one typed does not.
/// Edit Hole knows that from the hole's record while bolt, head and recess are as it opened
/// ([`HoleOpts::recess_record`]), as OK keeps it; otherwise it is the head's text for the gap.
pub(crate) fn recess_diameter(
    doc: &solidcraft_engine::doc::Document,
    opts: &HoleOpts,
    kind: usize,
    top: &str,
    eval: &dyn Fn(&str, ValueKind) -> Option<f64>,
) -> Option<f64> {
    let d = eval(top, ValueKind::Length).filter(|v| v.is_finite() && *v > 0.0)?;
    let recorded = opts.recess_record.as_ref().filter(|r| (r.0.as_str(), r.1, r.2.as_str()) == (opts.clearance_size.trim(), opts.head, top.trim()));
    let head_sized = opts.clearance && recorded.map_or_else(|| head_texts(opts, kind).is_some_and(|(head, _)| head == top.trim()), |r| r.3);
    Some(if head_sized { d + allowance_mm(doc, opts) } else { d })
}

/// The diameter, in mm, at the mouth of a counterbore whose wall leans out from the hole's axis
/// (#37694), `seat` its diameter at its floor as it is cut. None for a straight wall, and for a
/// depth or an angle that does not evaluate or that the hole refuses.
fn mouth_diameter(doc: &solidcraft_engine::doc::Document, seat: Option<f64>, depth: &str, angle: &str) -> Option<f64> {
    let values = doc.evaluation_values();
    let angle = solidcraft_engine::doc::Document::eval_as_features(&values, angle, ValueKind::Angle).ok()?;
    let depth = length_as_cut(doc, depth).filter(|d| *d > 0.0)?;
    let leans = angle > 0.0 && solidcraft_engine::doc::counterbore_angle_problem(angle).is_none();
    leans.then(|| 2.0 * cad_geom::axis_geom::leaning_wall_radius(seat.unwrap_or(f64::NAN) / 2.0, depth, angle)).filter(|d| d.is_finite())
}

/// The diameter, in mm, of the counterbore's or countersink's rim on the face for Hole Type `kind`,
/// `top` and `second` its two sizes as typed: [`recess_diameter`], and a counterbore's mouth
/// ([`mouth_diameter`]) where its wall leans out.
pub(crate) fn rim_diameter(
    doc: &solidcraft_engine::doc::Document,
    opts: &HoleOpts,
    kind: usize,
    [top, second]: [&str; 2],
    eval: &dyn Fn(&str, ValueKind) -> Option<f64>,
) -> Option<f64> {
    let seat = recess_diameter(doc, opts, kind, top, eval);
    let mouth = if kind == 1 { mouth_diameter(doc, seat, second, &opts.cb_angle) } else { None };
    mouth.or(seat)
}

/// The wall angle of the near and the far counterbore (#37694), empty for a straight wall, each
/// with the diameter its mouth then has on the face. Returns whether Enter was accepted in one.
pub(crate) fn wall_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut Kind) -> bool {
    let Kind::Hole { kind, cb_diameter, cb_depth, opts, .. } = k else { return false };
    let doc = &app.session.doc;
    let eval = |e: &str, k| doc.eval(e, k).ok();
    let mut entered = false;
    let mut row = |[id, label, mouth_id, mouth_label]: [&str; 4], angle: &mut String, seat: Option<f64>, depth: &str| {
        let field = Field::expr(id, label, angle, tr!("None")).with_quantity(Quantity::Angle).with_help(tr!("ui.hole_cb_angle_tip"));
        entered |= render(host, [field]);
        if let Some(mouth) = mouth_diameter(doc, seat, depth, angle) {
            let shown = crate::prefs::format_length(mouth, &doc.units, app.preferences.length_decimals);
            render(host, [Field::value(mouth_id, mouth_label, &shown)]);
        }
    };
    if *kind == 1 {
        let seat = recess_diameter(doc, opts, 1, cb_diameter, &eval);
        row(["cb_angle", "ui.hole_cb_angle", "cb_mouth", "ui.hole_cb_mouth"], &mut opts.cb_angle, seat, cb_depth);
    }
    if opts.far == 1 {
        let seat = length_as_cut(doc, &opts.far_diameter).filter(|d| *d > 0.0);
        row(["far_cb_angle", "ui.hole_far_cb_angle", "far_cb_mouth", "ui.hole_far_cb_mouth"], &mut opts.far_cb_angle, seat, &opts.far_depth);
    }
    entered
}

/// The bore's diameter as the options drill it, with their print allowance (#36051). Tapped bores
/// use the thread service's drill for the size, of any series: the size a text parameter or
/// expression comes to now. A custom size's draft or a Custom series' row with an error must not
/// illustrate its stale, last valid designation.
pub(crate) fn bore_diameter(
    doc: &solidcraft_engine::doc::Document,
    diameter: &str,
    opts: &HoleOpts,
    eval: &dyn Fn(&str, ValueKind) -> Option<f64>,
) -> Option<f64> {
    let nominal = nominal_bore_diameter(doc, diameter, opts, eval)?;
    Some(nominal + allowance_mm(doc, opts)).filter(|d| *d > 0.0)
}

/// [`bore_diameter`] without the allowance.
fn nominal_bore_diameter(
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

/// A choice in one of the dialog's dropdowns, which [`preview_section`] applies to a copy of the form.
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
pub(crate) fn preview_section(
    doc: &solidcraft_engine::doc::Document,
    form: &Kind,
    to_object: bool,
    choice: Choice,
    eval: &dyn Fn(&str, ValueKind) -> Option<f64>,
) -> Option<Section> {
    let mut k = form.clone();
    let mut to_object = to_object;
    let Kind::Hole { kind, opts, .. } = &mut k else { return None };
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
    section(doc, &k, to_object, eval)
}

/// What the form's hole looks like, for its picture.
fn section(doc: &solidcraft_engine::doc::Document, k: &Kind, to_object: bool, eval: &dyn Fn(&str, ValueKind) -> Option<f64>) -> Option<Section> {
    let Kind::Hole { diameter, depth, kind, cb_diameter, cb_depth, cs_diameter, cs_angle, opts } = k else { return None };
    let kind = *kind;
    let len = |e: &str| eval(e, ValueKind::Length).filter(|v| v.is_finite() && *v > 0.0);
    let angle = |e: &str, lo: f64, hi: f64, or: f64| eval(e, ValueKind::Angle).filter(|v| v.is_finite()).map_or(or, |v| (v / 2.0).clamp(lo, hi));
    let top = if kind == 2 { cs_diameter.as_str() } else { cb_diameter.as_str() };
    let bore = bore_diameter(doc, diameter, opts, eval);
    let ratio = match (bore, recess_diameter(doc, opts, kind, top, eval)) {
        (Some(d), Some(t)) if kind != 0 => (d / t).clamp(0.3, 0.8) as f32,
        _ if kind != 0 => 0.55,
        _ => 1.0,
    };
    let hc = if kind == 2 { len(opts.head_clearance.as_str()).unwrap_or(0.0) } else { 0.0 };
    let head_clearance = match len(cs_diameter.as_str()) {
        Some(d) if kind == 2 && hc > 0.0 => (hc / d).clamp(0.1, 2.0) as f32,
        _ => 0.0,
    };
    // A hole with a far seat comes out of the part: drawn, it runs through the block to the seat. A
    // rear recess (#37693) stays apart from its hole, and may be the narrower of the two.
    let far = opts.far;
    let far_ratio = match (bore, len(opts.far_diameter.as_str())) {
        (Some(d), Some(f)) => (d / f).clamp(0.3, if far == 3 { 2.0 } else { 0.8 }) as f32,
        _ => 0.55,
    };
    // A wall that leans out is drawn at least 10° off the axis, or a usual draft would not show.
    let lean = |e: &str| {
        eval(e, ValueKind::Angle)
            .filter(|v| *v > 0.0 && solidcraft_engine::doc::counterbore_angle_problem(*v).is_none())
            .map_or(0.0, |v| v.clamp(0.17, 1.0)) as f32
    };
    let section = Section {
        cb_lean: lean(&opts.cb_angle),
        far_lean: lean(&opts.far_cb_angle),
        far,
        far_ratio,
        far_half: angle(opts.far_angle.as_str(), 0.35, 1.3, std::f64::consts::FRAC_PI_4) as f32,
        kind,
        through: opts.all || matches!(far, 1 | 2),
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
                    (Some(d), Some(top)) => {
                        hc + (top - d).max(0.0) / (2.0 * angle(cs_angle.as_str(), 0.35, 1.3, std::f64::consts::FRAC_PI_4).det_tan())
                    }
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
    host: &mut impl ToolBody,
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
        fields.push((Dim::FarDepth.label(far), if far == 3 { &mut opts.far_wall } else { &mut opts.far_depth }));
    }
    if dims.contains(&Dim::FarAngle) {
        fields.push((Dim::FarAngle.label(far), &mut opts.far_angle));
    }
    if dims.contains(&Dim::FarDiameter) {
        fields.push((Dim::FarDiameter.label(far), &mut opts.far_diameter));
    }
    let dimensions = dims.into_iter().zip(fields).map(|(key, (label, value))| (key, label, value)).collect();
    let entered = render(host, [Field::accessory("hole_section", Accessory::HoleFigure { section, dimensions })]);
    if let Kind::Hole { kind, cb_diameter, cb_depth, cs_diameter, cs_angle, opts, .. } = k {
        match *kind {
            1 => opts.recess_drafts.remember(*kind, cb_diameter, cb_depth),
            2 => opts.recess_drafts.remember(*kind, cs_diameter, cs_angle),
            _ => {}
        }
    }
    entered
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
                        cb_lean: 0.0,
                        cs_half: std::f32::consts::FRAC_PI_4,
                        tip_half: 1.03,
                        far: 0,
                        far_ratio: 0.55,
                        far_half: std::f32::consts::FRAC_PI_4,
                        far_lean: 0.0,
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

    /// #37694: the section draws a counterbore whose wall leans out as wide as a straight one at its
    /// floor, where its diameter is, and wider at the face; the far one the same way, downwards.
    /// What the hole refuses is drawn straight.
    #[test]
    fn a_leaning_counterbore_is_drawn_narrow_at_its_floor_and_wide_at_the_face() {
        let doc = solidcraft_engine::doc::Document::new("preview");
        let eval = |e: &str, k: ValueKind| doc.eval(e, k).ok();
        // The right wall's points, top to bottom: the far one's are last.
        let wall = |near: &str, far: &str| -> Vec<Pos2> {
            let app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
            let mut form = crate::dialogs::Dialog::for_command(&app, "solid.hole").unwrap().kind;
            let Kind::Hole { kind, opts, .. } = &mut form else { panic!("not a hole") };
            *kind = 1;
            (opts.all, opts.far) = (true, 1);
            (opts.cb_angle, opts.far_cb_angle) = (near.into(), far.into());
            let section = section(&doc, &form, false, &eval).unwrap();
            let pic = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 200.0));
            let mut output = crate::fonts::test_context().run_ui(egui::RawInput::default(), |ui| paint(ui.painter(), pic, &section, &[]));
            output.textures_delta.clear();
            let mut walls = output.shapes.iter().filter_map(|s| match &s.shape {
                Shape::Path(p) if !p.closed && p.points.len() == 6 && p.points[0].x > 40.0 => Some(p.points.clone()),
                _ => None,
            });
            walls.next_back().expect("the right wall")
        };
        let straight = wall("", "");
        assert_eq!((straight[0].x, straight[5].x), (straight[1].x, straight[4].x), "{straight:?}");
        let leaning = wall("20 deg", "2 deg");
        assert_eq!((leaning[1], leaning[2]), (straight[1], straight[2]), "the floor keeps its place and width");
        assert_eq!((leaning[3], leaning[4]), (straight[3], straight[4]), "the far one's too");
        assert!(leaning[0].x > straight[0].x + 1.0 && leaning[0].y == straight[0].y, "{leaning:?}");
        assert!(leaning[5].x > straight[5].x + 1.0, "a small draft shows as well: {leaning:?}");
        assert_eq!(wall("90 deg", "-5 deg"), straight);
    }

    /// #37693: the section draws a blind hole and the recess behind it with material between them, the
    /// recess open at the bottom of the block and as wide against the hole as their sizes say, and
    /// lines the material left up with its field. A hole through all is drawn without one.
    #[test]
    fn a_rear_recess_is_drawn_apart_from_its_hole() {
        let doc = solidcraft_engine::doc::Document::new("preview");
        let eval = |e: &str, k: ValueKind| doc.eval(e, k).ok();
        let drawn = |all: bool, angled: bool, across: &str| {
            let app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
            let mut form = crate::dialogs::Dialog::for_command(&app, "solid.hole").unwrap().kind;
            let Kind::Hole { diameter, opts, .. } = &mut form else { panic!("not a hole") };
            *diameter = "4 mm".into();
            (opts.all, opts.angled, opts.far, opts.far_diameter) = (all, angled, 3, across.into());
            let section = section(&doc, &form, false, &eval).unwrap();
            let pic = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 200.0));
            let slots = [(Dim::Depth, 40.0), (Dim::FarDepth, 130.0), (Dim::FarDiameter, 158.0)]
                .map(|(dim, y)| (dim, Rect::from_min_size(pos2(120.0, y - 10.0), vec2(80.0, 20.0)), false));
            let mut output = crate::fonts::test_context().run_ui(egui::RawInput::default(), |ui| paint(ui.painter(), pic, &section, &slots));
            output.textures_delta.clear();
            let paths = |n: usize| {
                output
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        Shape::Path(p) if !p.closed && p.points.len() == n => Some(p.points.clone()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            };
            // The hole's right wall, and the bottom of the block with the recess in it.
            (paths(2).into_iter().find(|w| w[0].x == w[1].x && w[0].x > 40.0).expect("the wall"), paths(6).pop())
        };
        for angled in [false, true] {
            let (wall, bottom) = drawn(false, angled, "8 mm");
            let bottom = bottom.expect("a recess");
            let (end, floor) = (wall[1].y, bottom[2].y);
            assert!(end + 8.0 < floor && floor + 6.0 < bottom[0].y, "{end}, then {floor} in {}", bottom[0].y);
            assert!((end..floor).contains(&130.0) || angled, "the material left is at its field: {end} to {floor}");
            assert!(((bottom[3].x - 40.0) / (wall[0].x - 40.0) - 2.0).abs() < 1e-3, "twice as wide: {bottom:?}, {wall:?}");
        }
        let (wall, bottom) = drawn(false, false, "3 mm");
        assert!(bottom.expect("a recess")[3].x < wall[0].x, "narrower than its hole");
        assert_eq!(drawn(true, false, "8 mm").1, None);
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
    fn returning_to_a_bolt_size_restores_the_authored_recess() {
        crate::i18n::install();
        let ctx = crate::fonts::test_context();
        let mut opts = HoleOpts { clearance: true, head: 1, ..Default::default() };
        let mut diameter = String::new();
        let mut depth = String::new();
        let draw = |opts: &mut HoleOpts, diameter: &mut String, depth: &mut String| {
            let mut output = ctx.run_ui(Default::default(), |ui| head_row(ui, opts, 1, diameter, depth));
            output.textures_delta.clear();
        };
        draw(&mut opts, &mut diameter, &mut depth);
        diameter = "head_clearance".into();
        opts.clearance_size = "M5".into();
        draw(&mut opts, &mut diameter, &mut depth);
        assert_eq!(diameter, "9.5 mm");
        opts.clearance_size = "M4".into();
        draw(&mut opts, &mut diameter, &mut depth);
        assert_eq!(diameter, "head_clearance");
    }

    /// Owner, 2026-12-17: a mode switch keeps what was typed. With a Clearance tap the Head row
    /// keeps each Hole Type's diameter aside; a round trip Counterbore -> Countersink ->
    /// Counterbore shows the diameter typed last, not the one the counterbore had before.
    #[test]
    fn a_typed_top_diameter_survives_a_counterbore_countersink_round_trip() {
        crate::i18n::install();
        let ctx = crate::fonts::test_context();
        let mut opts = HoleOpts { clearance: true, clearance_size: "M5".into(), ..Default::default() };
        let (mut cb, mut depth) = ("9 mm".to_string(), "5 mm".to_string());
        let (mut cs, mut angle) = ("10 mm".to_string(), "90 deg".to_string());
        let draw = |opts: &mut HoleOpts, kind: usize, top: &mut String, second: &mut String| {
            let mut output = ctx.run_ui(Default::default(), |ui| head_row(ui, opts, kind, top, second));
            output.textures_delta.clear();
        };
        draw(&mut opts, 1, &mut cb, &mut depth);
        cb = "12 mm".into();
        draw(&mut opts, 1, &mut cb, &mut depth);
        carry_top_diameter(&mut opts, 1, 2, &cb, "9 mm", &mut cs, &angle);
        draw(&mut opts, 2, &mut cs, &mut angle);
        assert_eq!(cs, "12 mm", "first visit to Countersink");
        cs = "14 mm".into();
        draw(&mut opts, 2, &mut cs, &mut angle);
        carry_top_diameter(&mut opts, 2, 1, &cs, "10 mm", &mut cb, &depth);
        draw(&mut opts, 1, &mut cb, &mut depth);
        assert_eq!((cb.as_str(), depth.as_str()), ("14 mm", "5 mm"), "back on Counterbore: the diameter typed last, its own depth");
        carry_top_diameter(&mut opts, 1, 2, &cb, "9 mm", &mut cs, &angle);
        draw(&mut opts, 2, &mut cs, &mut angle);
        assert_eq!((cs.as_str(), angle.as_str()), ("14 mm", "90 deg"), "and on Countersink again");

        // A diameter a socket head filled was not typed: the countersink keeps its own.
        draw(&mut opts, 1, &mut cb, &mut depth);
        opts.head = 1;
        draw(&mut opts, 1, &mut cb, &mut depth);
        assert_eq!(cb, "9.5 mm", "M5 socket head");
        let before = cs.clone();
        carry_top_diameter(&mut opts, 1, 2, &cb, "9 mm", &mut cs, &angle);
        assert_eq!(cs, before, "a head's table diameter is not carried");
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

    /// #36051: the preview draws the hole as it is drilled, with its allowance: the M3 clearance
    /// bore 3.4 + 0.2 mm, and a counterbore the screw head filled in (ISO 4762 M3, 6.5 mm) 0.2 mm
    /// wider too, a counterbore typed by hand not. A modelled thread takes no allowance.
    #[test]
    fn the_preview_draws_the_hole_with_its_allowance() {
        let socket = SCREW_HEADS.iter().position(|h| h.1 == Some("ISO 4762")).unwrap();
        let mut opts = HoleOpts { clearance: true, clearance_size: "M3".into(), allowance: "0.2 mm".into(), head: socket, ..HoleOpts::default() };
        let eval = |e: &str, _: ValueKind| e.trim().trim_end_matches(" mm").parse::<f64>().ok();
        let doc = solidcraft_engine::doc::Document::new("preview");
        let mm = |v: Option<f64>| v.map(|v| (v * 1e6).round() / 1e6);
        assert_eq!(mm(bore_diameter(&doc, "9 mm", &opts, &eval)), Some(3.6));
        assert_eq!(mm(recess_diameter(&doc, &opts, 1, "7 mm", &eval)), Some(7.0), "typed");
        assert_eq!(mm(recess_diameter(&doc, &opts, 1, "6.5 mm", &eval)), Some(6.7), "sized to the head");
        opts.clearance = false;
        opts.tapped = true;
        opts.modeled = true;
        assert_eq!(allowance_mm(&doc, &opts), 0.0, "a modelled thread");
    }

    /// #36051: a bare allowance is in the design's unit, as the command reads it: 0.01 in an inch
    /// design is 0.254 mm on the bore (3.4 mm for M3) in the picture and the footprint, and
    /// `gap + 0.01` with `gap` 0.1 mm is 0.354 mm.
    #[test]
    fn the_preview_reads_a_bare_allowance_in_the_designs_unit() {
        let mut doc = solidcraft_engine::doc::Document::new("preview");
        doc.units = "in".into();
        doc.set_param("gap", "0.1 mm", Some("mm"), None).unwrap();
        for (allowance, mm) in [("0.01", 0.254), ("gap + 0.01", 0.354), ("0.01 mm", 0.01)] {
            let opts = HoleOpts { clearance: true, clearance_size: "M3".into(), allowance: allowance.into(), ..HoleOpts::default() };
            assert_eq!((allowance_mm(&doc, &opts) * 1e6).round() / 1e6, mm, "{allowance}");
        }
    }

    /// #36051: a gap given as a parameter goes as `head_gap` only while it comes to a size the
    /// command takes, read in the design's unit as the command reads it: in an inch design
    /// `gap - 0.02` is 0.01 in with `gap` 0.03 in, and -0.01 in with 0.01 in.
    #[test]
    fn a_gap_formula_goes_as_the_gap_only_in_the_commands_range() {
        let socket = SCREW_HEADS.iter().position(|h| h.1 == Some("ISO 4762")).unwrap();
        let opts = HoleOpts { clearance: true, clearance_size: "M3".into(), head: socket, ..HoleOpts::default() };
        for (gap, sent) in [("0.03 in", Some("gap - 0.02")), ("0.01 in", None), ("1 in", None)] {
            let mut doc = solidcraft_engine::doc::Document::new("inch");
            doc.units = "in".into();
            doc.set_param("gap", gap, Some("mm"), None).unwrap();
            assert_eq!(head_gap_formula(&doc, &opts, 1, "5.5 mm + 2 * (gap - 0.02)").as_deref(), sent, "{gap}");
        }
    }

    /// #36051: Edit Hole draws the recess from the hole's record while bolt, head and recess are as
    /// it opened: one typed at the head's 6.5 mm stays 6.5, one the head sized with a 0.3 mm gap
    /// (6.1 mm) grows by 0.2 mm to 6.3. A new size or head is guessed from the head's text again.
    #[test]
    fn edit_hole_draws_the_recess_its_record_says() {
        let socket = SCREW_HEADS.iter().position(|h| h.1 == Some("ISO 4762")).unwrap();
        let mut opts = HoleOpts { clearance: true, clearance_size: "M3".into(), allowance: "0.2 mm".into(), head: socket, ..HoleOpts::default() };
        let eval = |e: &str, _: ValueKind| e.trim().trim_end_matches(" mm").parse::<f64>().ok();
        let doc = solidcraft_engine::doc::Document::new("preview");
        let mm = |v: Option<f64>| v.map(|v| (v * 1e6).round() / 1e6);
        opts.recess_record = Some(("M3".into(), socket, "6.5 mm".into(), false));
        assert_eq!(mm(recess_diameter(&doc, &opts, 1, "6.5 mm", &eval)), Some(6.5), "typed at the head's size");
        opts.recess_record = Some(("M3".into(), socket, "6.1 mm".into(), true));
        assert_eq!(mm(recess_diameter(&doc, &opts, 1, "6.1 mm", &eval)), Some(6.3), "the head's, with another gap");
        opts.clearance_size = "M4".into();
        assert_eq!(mm(recess_diameter(&doc, &opts, 1, "6.1 mm", &eval)), Some(6.1), "a new size: the head's text decides");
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
                let section = preview_section(&solidcraft_engine::doc::Document::new("preview"), &form, false, choice, &|_, _| Some(10.0)).unwrap();
                crate::ui_kit::hole_figure::preview(ui, &section);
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
        // Stable dialog handles keep their old IDs while the captions use the diameter sign.
        crate::i18n::install();
        let english = solidcraft_ui_text::Locale::for_language("en");
        assert_eq!(english.label(TopDiameter.label(1)), "Counterbore ⌀");
        assert_eq!(english.label(TopDiameter.label(2)), "Countersink ⌀");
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
            cb_lean: 0.0,
            far_lean: 0.0,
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
