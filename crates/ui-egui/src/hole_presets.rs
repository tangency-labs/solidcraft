//! Personal, cross-design Hole parameter presets. Geometry references never enter this
//! library; recalling a preset only edits the open dialog, never the document.

use serde::{Deserialize, Serialize, de};
use solidcraft_engine::doc::{DocError, Document, expr};
use std::collections::BTreeMap;

use crate::dialogs::{Dialog, Kind};
use crate::ui_kit::{self, Text};
use solidcraft_ui_text::tr_by_id;

pub(crate) const MAX_PRESETS: usize = 64;
const MAX_NAME: usize = 96;
const MAX_EXPRESSION: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Style {
    Simple,
    Drilled,
    Counterbore,
    Countersink,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Extent {
    Distance,
    All,
    ToObject,
}

/// Additive thread options retain their defaults in older presets. Known options map to
/// the Hole form without design IDs; unknown options survive rename and refuse recall.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct ThreadOptions {
    /// `right` or `left`, under the name v0.24.0 saved it with.
    handedness: String,
    full_length: bool,
    depth: Option<String>,
    /// The thread cut into the wall, not only listed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    modeled: bool,
    /// A modelled thread's inner end: none is square; `standard` or `short` is ISO 3508's
    /// runout, any other text a fade length.
    #[serde(skip_serializing_if = "Option::is_none")]
    ease_out: Option<String>,
    /// A drill other than the tap maker's for the size; none: the tap maker's.
    #[serde(skip_serializing_if = "Option::is_none")]
    drill: Option<String>,
    /// The tolerance class of the Class row (`6H`).
    #[serde(skip_serializing_if = "Option::is_none")]
    class: Option<String>,
    #[serde(flatten)]
    unknown: BTreeMap<String, serde_json::Value>,
}

impl Default for ThreadOptions {
    fn default() -> Self {
        Self {
            handedness: "right".into(),
            full_length: true,
            depth: None,
            modeled: false,
            ease_out: None,
            drill: None,
            class: None,
            unknown: BTreeMap::new(),
        }
    }
}

/// ISO 3508's runouts by name, not a typed length.
fn named_runout(text: &str) -> bool {
    matches!(text, "standard" | "short")
}

/// A clearance hole for a bolt (the Clearance tap type): the size and fit the command takes,
/// the diameter only when it is not the table's for them, and a counterbore's cap screw head or a
/// countersink's countersunk head (the command's `head`) when it is sized to one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Clearance {
    size: String,
    fit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    diameter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    head: Option<String>,
    /// The head sized the counterbore at the preset's sizes, with a gap of its own (#36051): the
    /// recalled recess grows by the allowance. Older presets, and one whose recess was typed,
    /// have none and save the same bytes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    head_sized: bool,
}

/// The seat on the far side, where the hole comes out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum FarSeat {
    Counterbore {
        diameter: String,
        depth: String,
        /// Its wall angle, as `cb_angle` of the command's `far`: none with a straight wall.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cb_angle: Option<String>,
    },
    Countersink {
        diameter: String,
        angle: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Preset {
    name: String,
    style: Style,
    #[serde(default)]
    angled_bottom: bool,
    extent: Extent,
    diameter: String,
    depth: String,
    cb_diameter: String,
    cb_depth: String,
    cs_diameter: String,
    cs_angle: String,
    tip_angle: String,
    tapped: bool,
    thread: String,
    #[serde(default)]
    thread_options: ThreadOptions,
    /// Older presets have none: a simple or tapped hole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    clearance: Option<Clearance>,
    /// The print allowance on the diameter, as the command's `allowance` (#36051). Older presets,
    /// and a preset without one, have none and save the same bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    allowance: Option<String>,
    /// A counterbore's wall angle, as the command's `cb_angle` (#37694). Older presets, and one
    /// with a straight wall, have none and save the same bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cb_angle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    far: Option<FarSeat>,
    /// A counterbore's bridge layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bridge: Option<String>,
    /// A countersink's head clearance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    head_clearance: Option<String>,
}

fn valid_text(text: &str, max: usize) -> bool {
    text.len() <= max && !text.chars().any(char::is_control)
}

pub(crate) fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name == name.trim() && valid_text(name, MAX_NAME)
}

impl Preset {
    /// The shape of a saved preset: a valid name, bounded texts, and a value for every field
    /// the style, extent and tap type use (a clearance preset names a size and fit the table
    /// has, and a thread never).
    fn validate(&self) -> Result<(), &'static str> {
        if !valid_name(&self.name) {
            return Err("hole_presets.invalid_name");
        }
        let expressions =
            [&self.diameter, &self.depth, &self.cb_diameter, &self.cb_depth, &self.cs_diameter, &self.cs_angle, &self.tip_angle, &self.thread];
        if expressions.into_iter().any(|text| !valid_text(text, MAX_EXPRESSION))
            || self.allowance.as_ref().is_some_and(|text| text.trim().is_empty() || !valid_text(text, MAX_EXPRESSION))
            || (self.allowance.is_some() && self.tapped && self.thread_options.modeled)
            || self
                .cb_angle
                .as_ref()
                .is_some_and(|text| self.style != Style::Counterbore || text.trim().is_empty() || !valid_text(text, MAX_EXPRESSION))
        {
            return Err("hole_presets.invalid_parameters");
        }
        let far = match &self.far {
            Some(FarSeat::Counterbore { diameter, depth, cb_angle }) => [Some(diameter), Some(depth), cb_angle.as_ref()],
            Some(FarSeat::Countersink { diameter, angle }) => [Some(diameter), Some(angle), None],
            None => [None; 3],
        };
        if far
            .into_iter()
            .chain([self.bridge.as_ref(), self.head_clearance.as_ref(), self.thread_options.class.as_ref()])
            .flatten()
            .any(|text| text.trim().is_empty() || !valid_text(text, MAX_EXPRESSION))
        {
            return Err("hole_presets.invalid_parameters");
        }
        let mut required = if self.tapped || self.clearance.is_some() { Vec::new() } else { vec![&self.diameter] };
        if let Some(clearance) = &self.clearance
            && (self.tapped
                || !crate::dialogs_hole::CLEARANCE_FITS.iter().any(|f| f.1 == clearance.fit)
                || solidcraft_engine::cmd::clearance_diameter(&clearance.size, &clearance.fit).is_none()
                || clearance.diameter.as_ref().is_some_and(|text| text.trim().is_empty() || !valid_text(text, MAX_EXPRESSION))
                || clearance.head.as_deref().is_some_and(|head| !crate::dialogs_hole::SCREW_HEADS.iter().any(|h| h.1 == Some(head))))
        {
            return Err("hole_presets.invalid_parameters");
        }
        if self.extent == Extent::Distance {
            required.push(&self.depth);
        }
        match self.style {
            Style::Drilled if self.extent != Extent::All => required.push(&self.tip_angle),
            Style::Counterbore => required.extend([&self.cb_diameter, &self.cb_depth]),
            Style::Countersink => required.extend([&self.cs_diameter, &self.cs_angle]),
            Style::Simple | Style::Drilled => {}
        }
        if self.angled_bottom && self.extent != Extent::All && self.style != Style::Drilled {
            required.push(&self.tip_angle);
        }
        if self.tapped {
            required.push(&self.thread);
            if !self.thread_options.full_length {
                required.push(self.thread_options.depth.as_ref().ok_or("hole_presets.invalid_parameters")?);
            }
        }
        if required.into_iter().any(|text| text.trim().is_empty())
            || self.thread_options.depth.as_ref().is_some_and(|text| !valid_text(text, MAX_EXPRESSION))
            || self.thread_options.ease_out.as_ref().is_some_and(|text| text.trim().is_empty() || !valid_text(text, MAX_EXPRESSION))
            || self.thread_options.drill.as_ref().is_some_and(|text| text.trim().is_empty() || !valid_text(text, MAX_EXPRESSION))
            || (self.thread_options.ease_out.is_some() && !(self.tapped && self.thread_options.modeled))
            || !["right", "left"].contains(&self.thread_options.handedness.as_str())
            || self.thread_options.unknown.len() > 8
            || self.thread_options.unknown.iter().any(|(key, value)| {
                key.is_empty()
                    || !valid_text(key, 64)
                    || match value {
                        serde_json::Value::String(text) => !valid_text(text, MAX_EXPRESSION),
                        serde_json::Value::Bool(_) | serde_json::Value::Number(_) | serde_json::Value::Null => false,
                        _ => true,
                    }
            })
        {
            return Err("hole_presets.invalid_parameters");
        }
        Ok(())
    }

    /// The open Hole dialog as a preset: lengths made portable across designs (a bare number
    /// takes this design's unit), the thread or clearance options as the command takes them,
    /// and no geometry references.
    fn capture(d: &Dialog, name: &str, doc: &Document) -> Result<Self, &'static str> {
        // A parameter pulled in the model (#41261) is saved by its name, not with its new value.
        let mut named = d.kind.clone();
        crate::hole_params::settle(&mut named);
        let Kind::Hole { diameter, depth, kind, cb_diameter, cb_depth, cs_diameter, cs_angle, opts } = &named else {
            return Err("hole_presets.invalid_parameters");
        };
        if opts.tapped && crate::dialogs_thread::hole_thread_error(opts).is_some() {
            return Err("hole_presets.invalid_parameters");
        }
        let (values, _) = doc.param_values();
        let lookup = |name: &str| values.get(name).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{name}`")));
        let portable_length = |text: &str, active: bool| -> Result<String, &'static str> {
            if text.trim().is_empty() {
                return Ok(text.into());
            }
            let checked = expr::eval_with(text, &lookup).and_then(|value| {
                value.to_kind(expr::Kind::Length)?;
                Ok(value)
            });
            let value = match checked {
                Ok(value) => value,
                // Hidden fields may contain an unfinished edit. Keep bounded text for
                // later editing; only dimensions used by this style/extent must parse.
                Err(_) if !active => return Ok(text.into()),
                Err(_) => return Err("hole_presets.invalid_parameters"),
            };
            if value.unitless() {
                let unit = expr::length_unit_or_mm(&doc.units);
                // Keep the expression, not its evaluated number. Explicit mm matters too:
                // an unsuffixed value would otherwise acquire the destination design's unit.
                Ok(if expr::is_bare_number(text) { format!("{} {unit}", text.trim()) } else { format!("({text}) * 1 {unit}") })
            } else {
                Ok(text.into())
            }
        };
        let preset = Self {
            name: name.trim().into(),
            style: match *kind {
                0 if opts.angled => Style::Drilled,
                0 => Style::Simple,
                1 => Style::Counterbore,
                2 => Style::Countersink,
                _ => return Err("hole_presets.invalid_parameters"),
            },
            angled_bottom: opts.angled,
            extent: if d.inputs.iter().any(|input| input.label == "To Object") {
                Extent::ToObject
            } else if opts.all {
                Extent::All
            } else {
                Extent::Distance
            },
            diameter: portable_length(diameter, !opts.tapped && !opts.clearance)?,
            depth: portable_length(depth, !opts.all && !d.inputs.iter().any(|input| input.label == "To Object"))?,
            cb_diameter: portable_length(cb_diameter, *kind == 1)?,
            cb_depth: portable_length(cb_depth, *kind == 1)?,
            cs_diameter: portable_length(cs_diameter, *kind == 2)?,
            cs_angle: cs_angle.clone(),
            tip_angle: opts.tip_angle.clone(),
            tapped: opts.tapped,
            thread: opts.thread.clone(),
            thread_options: if opts.tapped {
                ThreadOptions {
                    handedness: if opts.hand == solidcraft_engine::doc::thread_forms::ThreadHand::Left { "left".into() } else { "right".into() },
                    full_length: opts.thread_full_depth,
                    depth: if opts.thread_full_depth { None } else { Some(portable_length(&opts.thread_depth, true)?) },
                    modeled: opts.modeled,
                    // The runout as the command takes it: a named one, or the fade's length.
                    ease_out: match opts.ease_out.param() {
                        Some(serde_json::Value::String(text)) if opts.modeled && named_runout(&text) => Some(text),
                        Some(_) if opts.modeled => Some(portable_length(&opts.ease_out.length, true)?),
                        _ => None,
                    },
                    drill: opts.drill.as_deref().filter(|d| !d.trim().is_empty()).map(|d| portable_length(d, true)).transpose()?,
                    class: opts.thread_class.clone(),
                    unknown: BTreeMap::new(),
                }
            } else {
                ThreadOptions::default()
            },
            clearance: if opts.clearance {
                Some(Clearance {
                    size: opts.clearance_size.trim().into(),
                    fit: crate::dialogs_hole::CLEARANCE_FITS.get(opts.clearance_fit).map_or("", |f| f.1).into(),
                    diameter: opts.clearance_diameter.as_deref().filter(|d| !d.trim().is_empty()).map(|d| portable_length(d, true)).transpose()?,
                    head: crate::dialogs_hole::SCREW_HEADS
                        .get(opts.head)
                        .and_then(|h| h.1)
                        .filter(|standard| matches!(*kind, 1 | 2) && crate::dialogs_hole::head_hole_kind(standard) == *kind)
                        .map(Into::into),
                    head_sized: match *kind {
                        1 => crate::dialogs_hole::head_sized_record(opts, cb_diameter),
                        2 => crate::dialogs_hole::head_sized_record(opts, cs_diameter),
                        _ => false,
                    },
                })
            } else {
                None
            },
            // None on a modelled thread, which takes none (the dialog sends none there either).
            allowance: Some(opts.allowance.trim())
                .filter(|text| !text.is_empty() && !(opts.tapped && opts.modeled))
                .map(|text| portable_length(text, true))
                .transpose()?,
            cb_angle: Some(opts.cb_angle.trim()).filter(|text| *kind == 1 && !text.is_empty()).map(Into::into),
            far: match opts.far {
                1 => Some(FarSeat::Counterbore {
                    diameter: portable_length(&opts.far_diameter, true)?,
                    depth: portable_length(&opts.far_depth, true)?,
                    cb_angle: Some(opts.far_cb_angle.trim()).filter(|text| !text.is_empty()).map(Into::into),
                }),
                2 => Some(FarSeat::Countersink { diameter: portable_length(&opts.far_diameter, true)?, angle: opts.far_angle.clone() }),
                _ => None,
            },
            bridge: Some(opts.bridge.trim()).filter(|text| *kind == 1 && !text.is_empty()).map(|text| portable_length(text, true)).transpose()?,
            head_clearance: Some(opts.head_clearance.trim())
                .filter(|text| *kind == 2 && !text.is_empty())
                .map(|text| portable_length(text, true))
                .transpose()?,
        };
        preset.validate()?;
        Ok(preset)
    }

    fn same_parameters(&self, other: &Self) -> bool {
        let normalized = |preset: &Self| {
            let mut p = preset.clone();
            p.name.clear();
            p.angled_bottom |= p.style == Style::Drilled;
            if p.style == Style::Drilled {
                p.style = Style::Simple;
            }
            // Unknown options cannot be captured by this form and cannot be overwritten.
            p.thread_options.unknown.clear();
            if !p.tapped {
                p.thread_options = ThreadOptions::default();
            } else if p.thread_options.full_length {
                p.thread_options.depth = None;
            }
            p
        };
        normalized(self) == normalized(other)
    }

    /// Whether the values a preset would run with evaluate in `doc`: only the fields its
    /// style, extent and tap type use, so an unfinished edit in a hidden field (the Simple
    /// diameter behind a clearance or tapped hole) does not block saving.
    fn validate_active(&self, doc: &Document) -> Result<(), &'static str> {
        let length = |text: &str| doc.eval(text, expr::Kind::Length).is_ok_and(|v| v.is_finite() && v > 0.0);
        let angle = |text: &str| doc.eval(text, expr::Kind::Angle).is_ok_and(|v| v.is_finite() && v > 0.0 && v < std::f64::consts::PI);
        let wall = |text: &str| doc.eval(text, expr::Kind::Angle).is_ok_and(|v| solidcraft_engine::doc::counterbore_angle_problem(v).is_none());
        let style_valid = match self.style {
            Style::Counterbore => length(&self.cb_diameter) && length(&self.cb_depth),
            Style::Countersink => length(&self.cs_diameter) && angle(&self.cs_angle),
            Style::Simple | Style::Drilled => true,
        };
        let far_valid = match &self.far {
            Some(FarSeat::Counterbore { diameter, depth, cb_angle }) => length(diameter) && length(depth) && cb_angle.as_deref().is_none_or(wall),
            Some(FarSeat::Countersink { diameter, angle: a }) => length(diameter) && angle(a),
            None => true,
        };
        if !style_valid
            || !far_valid
            || self.bridge.as_deref().is_some_and(|text| !length(text))
            || self.head_clearance.as_deref().is_some_and(|text| !doc.eval(text, expr::Kind::Length).is_ok_and(|v| v.is_finite() && v >= 0.0))
            || (!self.tapped && self.clearance.is_none() && !length(&self.diameter))
            || self.clearance.as_ref().and_then(|c| c.diameter.as_deref()).is_some_and(|text| !length(text))
            || (self.extent == Extent::Distance && !length(&self.depth))
            || (self.extent != Extent::All && (self.angled_bottom || self.style == Style::Drilled) && !angle(&self.tip_angle))
            || (self.tapped && crate::dialogs_thread::check_hole_thread(&self.thread).is_err())
            || self.thread_options.ease_out.as_deref().is_some_and(|text| !named_runout(text) && !length(text))
            || self
                .thread_options
                .drill
                .as_deref()
                .is_some_and(|text| !doc.eval(text, expr::Kind::Length).is_ok_and(|v| crate::dialogs_thread::drill_accepted(&self.thread, v)))
            || (self.tapped && !self.thread_options.full_length && self.thread_options.depth.as_deref().is_none_or(|text| !length(text)))
            // An allowance may be negative: any finite length.
            || self.allowance.as_deref().is_some_and(|text| !doc.eval(text, expr::Kind::Length).is_ok_and(f64::is_finite))
            || self.cb_angle.as_deref().is_some_and(|text| !wall(text))
        {
            return Err("hole_presets.invalid_parameters");
        }
        Ok(())
    }

    /// Fills the open Hole dialog from the preset: every size, the style, extent, tap type and
    /// thread or clearance options; the dialog's picks stay. A preset with options this build
    /// does not know is refused rather than recalled in part.
    fn recall(&self, d: &mut Dialog) -> Result<(), &'static str> {
        self.validate()?;
        if !self.thread_options.unknown.is_empty() {
            return Err("hole_presets.unsupported_options");
        }
        let Kind::Hole { diameter, depth, kind, cb_diameter, cb_depth, cs_diameter, cs_angle, opts } = &mut d.kind else {
            return Err("hole_presets.invalid_parameters");
        };
        diameter.clone_from(&self.diameter);
        depth.clone_from(&self.depth);
        *kind = match self.style {
            Style::Simple | Style::Drilled => 0,
            Style::Counterbore => 1,
            Style::Countersink => 2,
        };
        cb_diameter.clone_from(&self.cb_diameter);
        cb_depth.clone_from(&self.cb_depth);
        cs_diameter.clone_from(&self.cs_diameter);
        cs_angle.clone_from(&self.cs_angle);
        // Drilled is the legacy representation; recesses have an independent bottom choice.
        opts.angled = self.angled_bottom || self.style == Style::Drilled;
        opts.tip_angle.clone_from(&self.tip_angle);
        opts.all = self.extent == Extent::All;
        opts.tapped = self.tapped;
        opts.thread.clone_from(&self.thread);
        opts.custom_thread = None;
        // A custom thread's rows are filled from its designation again.
        opts.custom_rows = None;
        opts.clearance = self.clearance.is_some();
        // The preset's bolt is the size it names: a bolt the dialog's hole followed as a text
        // parameter is not sent for it (#36051).
        opts.clearance_follows = None;
        opts.allowance = self.allowance.clone().unwrap_or_default();
        opts.cb_angle = self.cb_angle.clone().unwrap_or_default();
        opts.thread_class.clone_from(&self.thread_options.class);
        opts.bridge = self.bridge.clone().unwrap_or_default();
        opts.head_clearance = self.head_clearance.clone().unwrap_or_default();
        opts.far = match &self.far {
            Some(FarSeat::Counterbore { diameter, depth, cb_angle }) => {
                opts.far_diameter.clone_from(diameter);
                opts.far_depth.clone_from(depth);
                opts.far_cb_angle = cb_angle.clone().unwrap_or_default();
                1
            }
            Some(FarSeat::Countersink { diameter, angle }) => {
                opts.far_diameter.clone_from(diameter);
                opts.far_angle.clone_from(angle);
                2
            }
            None => 0,
        };
        opts.head = 0;
        opts.head_filled = None;
        opts.recess_record = None;
        opts.clearance_drafts.clear();
        *opts.recess_drafts = Default::default();
        if let Some(clearance) = &self.clearance {
            opts.clearance_size.clone_from(&clearance.size);
            opts.clearance_fit =
                crate::dialogs_hole::CLEARANCE_FITS.iter().position(|f| f.1 == clearance.fit).unwrap_or(crate::dialogs_hole::NORMAL_FIT);
            opts.clearance_diameter.clone_from(&clearance.diameter);
            opts.head = crate::dialogs_hole::SCREW_HEADS.iter().position(|h| h.1.is_some() && h.1 == clearance.head.as_deref()).unwrap_or(0);
            // The preset's own counterbore sizes stay: they count as filled for this head and size.
            opts.head_filled = (opts.head != 0).then(|| (opts.head, opts.clearance_size.trim().to_string()));
            // And the head sized them, where it did.
            if clearance.head_sized && opts.head != 0 {
                let recess = if self.style == Style::Countersink { &self.cs_diameter } else { &self.cb_diameter };
                opts.recess_record = Some((opts.clearance_size.trim().to_string(), opts.head, recess.trim().to_string(), true));
            }
        }
        opts.thread_full_depth = self.thread_options.full_length;
        opts.hand = if self.thread_options.handedness == "left" {
            solidcraft_engine::doc::thread_forms::ThreadHand::Left
        } else {
            solidcraft_engine::doc::thread_forms::ThreadHand::Right
        };
        opts.thread_depth = self.thread_options.depth.clone().unwrap_or_else(|| crate::dialogs::HoleOpts::default().thread_depth);
        opts.modeled = self.thread_options.modeled;
        opts.drill.clone_from(&self.thread_options.drill);
        opts.ease_out = match self.thread_options.ease_out.as_deref() {
            None => crate::dialogs_thread::Ease::default(),
            Some(text) if named_runout(text) => crate::dialogs_thread::Ease { fade: true, short: text == "short", ..Default::default() },
            Some(text) => crate::dialogs_thread::Ease { fade: true, length: text.into(), short: false },
        };
        // Existing placement picks stay with this dialog. To Object stores its mode only:
        // recalling it always asks for a fresh destination in the current design.
        crate::dialogs::preset_to_object(d, self.extent == Extent::ToObject);
        Ok(())
    }
}

/// Stored as one preference array. A malformed row cannot discard unrelated preferences
/// or valid rows. Bound the retained rows and all user-controlled strings.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Library(Vec<Preset>);

impl<'de> Deserialize<'de> for Library {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct LibraryVisitor;
        impl<'de> de::Visitor<'de> for LibraryVisitor {
            type Value = Library;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an array of personal Hole presets")
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Library, A::Error> {
                let mut library = Library::default();
                for _ in 0..MAX_PRESETS {
                    let Some(row) = seq.next_element::<serde_json::Value>()? else { return Ok(library) };
                    if let Ok(preset) = serde_json::from_value::<Preset>(row)
                        && preset.validate().is_ok()
                        && library.find(&preset.name).is_none()
                    {
                        library.0.push(preset);
                    }
                }
                while seq.next_element::<de::IgnoredAny>()?.is_some() {}
                Ok(library)
            }
        }
        deserializer.deserialize_seq(LibraryVisitor)
    }
}

impl Library {
    fn find(&self, name: &str) -> Option<usize> {
        if name.is_empty() {
            return None;
        }
        self.0.iter().position(|item| item.name == name).or_else(|| {
            let folded = name.to_lowercase();
            self.0.iter().position(|item| item.name.to_lowercase() == folded)
        })
    }

    fn save(&mut self, d: &Dialog, name: &str, doc: &Document) -> Result<(), &'static str> {
        if self.find(name.trim()).is_some() {
            return Err("hole_presets.name_exists");
        }
        if self.0.len() >= MAX_PRESETS {
            return Err("hole_presets.full");
        }
        self.0.push(Preset::capture(d, name, doc)?);
        Ok(())
    }

    fn modified(&self, selected: &str, d: &Dialog, doc: &Document) -> bool {
        self.find(selected).and_then(|index| self.0.get(index)).is_some_and(|saved| match Preset::capture(d, &saved.name, doc) {
            Ok(current) => !current.same_parameters(saved),
            Err(_) => true,
        })
    }

    fn overwrite(&mut self, selected: &str, d: &Dialog, doc: &Document) -> Result<(), &'static str> {
        let index = self.find(selected).ok_or("hole_presets.missing")?;
        let saved = self.0.get(index).ok_or("hole_presets.missing")?;
        if !saved.thread_options.unknown.is_empty() {
            return Err("hole_presets.unsupported_overwrite");
        }
        let candidate = Preset::capture(d, &saved.name, doc)?;
        candidate.validate_active(doc)?;
        // Capture and all validation finish before the existing record is replaced.
        *self.0.get_mut(index).ok_or("hole_presets.missing")? = candidate;
        Ok(())
    }

    fn rename_matching(&mut self, old: &str, new: &str, expected: Option<&serde_json::Value>) -> Result<(), &'static str> {
        let new = new.trim();
        if !valid_name(new) {
            return Err("hole_presets.invalid_name");
        }
        let index = self.find(old).ok_or("hole_presets.missing")?;
        if let Some(expected) = expected
            && !self.0.get(index).is_some_and(|item| crate::tool_form::presets::same_record(item, expected))
        {
            return Err("hole_presets.missing");
        }
        if self.find(new).is_some_and(|other| other != index) {
            return Err("hole_presets.name_exists");
        }
        let preset = self.0.get_mut(index).ok_or("hole_presets.missing")?;
        preset.name = new.into();
        Ok(())
    }
}

/// The name the last hole's settings are kept under: a preset's row needs one, and it is never shown.
const LAST_HOLE: &str = "Last hole";

/// The settings of the last new Hole applied with Remember the last hole's settings on
/// (`hole_remember`), kept in preferences as a preset is, without geometry references, so a new
/// Hole opens with them after a restart too. A saved row this version can't read or check is
/// dropped, never the other preferences.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct LastHole(Option<Preset>);

impl<'de> Deserialize<'de> for LastHole {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let row = serde_json::Value::deserialize(deserializer)?;
        Ok(Self(serde_json::from_value::<Preset>(row).ok().filter(|preset| preset.validate().is_ok())))
    }
}

/// After a new Hole is applied: with `hole_remember` on, its settings become the last hole's.
/// A dialog whose settings can't be kept (no Hole, a value that no longer evaluates) leaves the
/// last ones as they were, and so does Edit Holes on a folder, which edits holes already made.
pub(crate) fn remember_last(app: &mut crate::SolveApp, d: &Dialog) {
    if !app.preferences.hole_remember || d.editing.is_some() || crate::hole_folder::active(d) {
        return;
    }
    if let Ok(preset) = Preset::capture(d, LAST_HOLE, &app.session.doc)
        && preset.validate_active(&app.session.doc).is_ok()
    {
        crate::prefs::remember_send_choice(app, |p| p.hole_last = LastHole(Some(preset.clone())));
    }
}

/// The Hole dialog's Options, modes of the Hole tool kept for the next time: Remember the last
/// hole's settings (`hole_remember`) for a new Hole only, as an edit, or Edit Holes on a folder,
/// changes holes already made; and, with Single placement, Snap to sketch points off the face
/// (`hole_off_face_points`), in an edit too, where a pick places the hole again.
pub(crate) fn options(app: &mut crate::SolveApp, host: &mut impl crate::dialogs::tool_body::ToolBody, d: &Dialog) {
    let Kind::Hole { opts, .. } = &d.kind else { return };
    use crate::tool_form::Field;
    let (mut off_face, mut remember) = (app.preferences.hole_off_face_points, app.preferences.hole_remember);
    let mut rows = Vec::new();
    if !opts.multiple && !crate::hole_folder::active(d) {
        rows.push(Field::toggle("hole_off_face_points", tr!("hole.off_face_points"), &mut off_face).with_help(tr!("hole.off_face_points_tip")));
    }
    if d.editing.is_none() {
        rows.push(Field::toggle("remember_hole", tr!("hole.remember_last"), &mut remember).with_help(tr!("hole.remember_last_tip")));
    }
    if !rows.is_empty() {
        host.show([Field::section("hole_options", "Options", true, rows)]);
    }
    if off_face != app.preferences.hole_off_face_points {
        crate::prefs::remember_send_choice(app, |p| p.hole_off_face_points = off_face);
    }
    if remember != app.preferences.hole_remember {
        crate::prefs::remember_send_choice(app, |p| p.hole_remember = remember);
    }
}

/// A new Hole dialog, with `hole_remember` on, starts from the last hole's settings: its picks
/// stay, and the input to pick next stays the one it was (a To Object extent adds its input
/// after the others, waiting for a pick). Settings that don't evaluate in this design (a
/// parameter it lacks) are left out, so the dialog opens with its usual defaults.
pub(crate) fn recall_last(app: &crate::SolveApp, d: &mut Dialog) {
    let Some(preset) = app.preferences.hole_last.0.as_ref() else { return };
    if !app.preferences.hole_remember
        || d.editing.is_some()
        || !matches!(d.kind, Kind::Hole { .. })
        || preset.validate_active(&app.session.doc).is_err()
    {
        return;
    }
    let active = d.active;
    if preset.recall(d).is_ok() {
        d.active = active;
    }
}

use crate::tool_form::presets::{NamePrompt, PersonalState};

/// One hook above the existing Hole form. Only the library is persisted in preferences;
/// selection, errors and the naming prompt belong to this dialog's temporary UI state.
pub(crate) fn rows(host: &mut impl crate::dialogs::tool_body::ToolBody, d: &mut Dialog, library: &mut Library, doc: &Document) {
    if !matches!(d.kind, Kind::Hole { .. }) {
        return;
    }
    if !host.expanded("personal_hole_presets", "hole_presets.title", false) {
        return;
    }
    let mut state = d.personal_presets.take().unwrap_or_default();
    let intent = crate::tool_form::presets::personal(
        host,
        crate::tool_form::presets::Personal {
            prefix: "hole_presets",
            label: "preset",
            count: library.0.len(),
            name: &|index| library.0.get(index).map(|item| item.name.as_str()),
            active: library.find(&state.selected),
            selected: &state.selected,
            modified: library.modified(&state.selected, d, doc),
            confirming: state.confirming_delete.is_some(),
            error: state.error.filter(|_| state.prompt.is_none()),
        },
    );
    if let Some(selected) = intent.select
        && selected != state.selected
    {
        state.selected = selected;
        state.error = library.find(&state.selected).and_then(|index| library.0.get(index)).and_then(|item| item.recall(d).err());
        state.prompt = None;
        state.confirming_delete = None;
    }
    if intent.overwrite {
        state.error = library.overwrite(&state.selected, d, doc).err();
        state.confirming_delete = None;
    }
    if intent.save || intent.rename {
        let target = intent
            .rename
            .then(|| library.find(&state.selected).and_then(|i| library.0.get(i)).and_then(|item| serde_json::to_value(item).ok()))
            .flatten();
        state.prompt = Some(NamePrompt { name: if intent.rename { state.selected.clone() } else { String::new() }, renaming: intent.rename, target });
        state.error = None;
        state.confirming_delete = None;
    }
    if intent.delete {
        state.confirming_delete = library.find(&state.selected).and_then(|i| library.0.get(i)).and_then(|item| serde_json::to_value(item).ok());
        state.error = None;
    }
    if intent.confirm {
        let matched = state.confirming_delete.as_ref().and_then(|expected| {
            let index = library.find(&state.selected)?;
            let item = library.0.get(index)?;
            crate::tool_form::presets::same_record(item, expected).then_some(index)
        });
        if let Some(index) = matched {
            library.0.remove(index);
            *state = PersonalState::default();
        } else {
            state.confirming_delete = None;
            state.error = Some("hole_presets.missing");
        }
    } else if intent.cancel {
        state.confirming_delete = None;
    }
    d.personal_presets = Some(state);
}

/// Global shortcuts run before dialogs. A pending name modal owns their keyboard even
/// when Escape has already blurred its text field. Stale state cannot block other tools.
pub(crate) fn name_prompt_open(dialog: Option<&Dialog>) -> bool {
    dialog.is_some_and(|d| matches!(&d.kind, Kind::Hole { .. }) && d.personal_presets.as_ref().is_some_and(|state| state.prompt.is_some()))
}

/// Draw after the Hole card so the modal owns input and its footer handles. `true` also
/// covers the confirmation frame: Enter/Cancel must never reach the underlying Hole.
pub(crate) fn name_prompt(ctx: &egui::Context, d: &mut Dialog, library: &mut Library, doc: &Document) -> bool {
    if !matches!(d.kind, Kind::Hole { .. }) {
        return false;
    }
    let Some(mut prompt) = d.personal_presets.as_mut().and_then(|state| state.prompt.take()) else { return false };
    let mut state = d.personal_presets.take().unwrap_or_default();
    let title = tr_by_id(if prompt.renaming { "hole_presets.rename" } else { "hole_presets.save" });
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("personal_hole_preset_name"), "save", title)
        .actions(if prompt.renaming { tr!("hole_presets.rename") } else { solidcraft_ui_text::tr_label("Save") }, "Cancel", None)
        .show(ctx, true, |ui| {
            ui_kit::row(ui, "hole_presets.name", |ui| ui_kit::focused_text_field(ui, &mut prompt.name, tr!("hole_presets.name_hint")));
            // Retain over-limit names for a clear validation error, but bound UI storage too.
            if prompt.name.len() > MAX_EXPRESSION {
                let end = prompt.name.char_indices().map(|(index, _)| index).take_while(|index| *index <= MAX_EXPRESSION).last().unwrap_or(0);
                prompt.name.truncate(end);
            }
            if let Some(error) = state.error {
                ui_kit::text(ui, tr_by_id(error), Text::Report("hole_presets_name_error", true));
            }
        });
    ctx.input_mut(|input| {
        input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
        input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
    });
    if closed || action == ui_kit::Action::Cancel {
        state.error = None;
    } else if action == ui_kit::Action::Ok {
        state.error = if prompt.renaming {
            library.rename_matching(&state.selected, &prompt.name, prompt.target.as_ref()).err()
        } else {
            library.save(d, &prompt.name, doc).err()
        };
        if state.error.is_none() {
            state.selected = prompt.name.trim().into();
        } else {
            state.prompt = Some(prompt);
        }
    } else {
        state.prompt = Some(prompt);
    }
    d.personal_presets = Some(state);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hole_presets_recall_the_far_seat_class_bridge_and_head_clearance() {
        let harness = crate::scenario::Harness::new();
        let doc = Document::default();
        let fresh = || Dialog::for_command(&harness.app, "solid.hole").unwrap();
        let choices = |d: &Dialog| {
            let Kind::Hole { opts, .. } = &d.kind else { panic!("expected Hole") };
            let far = [opts.far_diameter.clone(), opts.far_depth.clone(), opts.far_angle.clone()];
            (opts.far, far, opts.bridge.clone(), opts.head_clearance.clone(), opts.thread_class.clone())
        };
        let plain = Preset::capture(&fresh(), "Plain", &doc).unwrap();
        for (recess, far_seat) in [(1, 2), (2, 1)] {
            let mut dialog = fresh();
            let Kind::Hole { kind, opts, .. } = &mut dialog.kind else { panic!("expected Hole") };
            *kind = recess;
            (opts.all, opts.tapped, opts.thread, opts.thread_class) = (true, true, "M6".into(), Some("6H".into()));
            (opts.far, opts.far_diameter) = (far_seat, "13 mm".into());
            (opts.far_depth, opts.far_angle) = ("4 mm".into(), "100 deg".into());
            if recess == 1 {
                opts.bridge = "0.2 mm".into();
            } else {
                opts.head_clearance = "1.5 mm".into();
            }
            let preset = Preset::capture(&dialog, "Seated", &doc).unwrap();
            assert!(!preset.same_parameters(&plain));
            let stored = serde_json::from_value::<Preset>(serde_json::to_value(&preset).unwrap()).unwrap();
            stored.validate_active(&doc).unwrap();
            let mut recalled = fresh();
            stored.recall(&mut recalled).unwrap();
            let (far, sizes, bridge, head_clearance, class) = choices(&recalled);
            let (_, typed, ..) = choices(&dialog);
            assert_eq!((far, &sizes[0], &sizes[far_seat]), (far_seat, &typed[0], &typed[far_seat]));
            assert_eq!((bridge.as_str(), head_clearance.as_str()), if recess == 1 { ("0.2 mm", "") } else { ("", "1.5 mm") });
            assert_eq!(class.as_deref(), Some("6H"));
            plain.recall(&mut dialog).unwrap();
            let (far, _, bridge, head_clearance, class) = choices(&dialog);
            assert_eq!((far, bridge.as_str(), head_clearance.as_str(), class), (0, "", "", None), "a preset without them takes them off");
        }
    }

    #[test]
    fn hole_presets_recall_preserves_current_reference_distances() {
        let harness = crate::scenario::Harness::new();
        let mut dialog = Dialog::for_command(&harness.app, "solid.hole").unwrap();
        let Kind::Hole { opts, .. } = &mut dialog.kind else { panic!("expected Hole") };
        opts.refs.distance = ["10 mm".into(), "12 mm".into()];
        let preset = Preset::capture(&dialog, "Portable", &Document::default()).unwrap();
        let saved = serde_json::to_value(&preset).unwrap();
        assert!(saved.get("references").is_none() && saved.get("refs").is_none());
        let Kind::Hole { opts, .. } = &mut dialog.kind else { panic!("expected Hole") };
        opts.refs.distance = ["17 mm".into(), "18 mm".into()];
        let references = opts.refs.clone();
        let inputs = dialog.inputs.clone();
        preset.recall(&mut dialog).unwrap();
        let Kind::Hole { opts, .. } = &dialog.kind else { panic!("expected Hole") };
        assert_eq!(*opts.refs, *references);
        assert_eq!(dialog.inputs, inputs);
    }

    /// #37694: a counterbore's preset keeps its wall angle; recalled over a hole with another one it
    /// brings its own back, a straight wall included. Without an angle, and on another hole type,
    /// the preset saves the same bytes as before, and an angle no hole takes is refused.
    #[test]
    fn hole_presets_keep_a_counterbores_wall_angle() {
        let harness = crate::scenario::Harness::new();
        let doc = Document::default();
        let mut dialog = Dialog::for_command(&harness.app, "solid.hole").unwrap();
        let set = |dialog: &mut Dialog, to: usize, angle: &str| {
            let Kind::Hole { kind, opts, .. } = &mut dialog.kind else { panic!("expected Hole") };
            (*kind, opts.cb_angle) = (to, angle.into());
        };
        let angle = |dialog: &Dialog| {
            let Kind::Hole { opts, .. } = &dialog.kind else { panic!("expected Hole") };
            opts.cb_angle.clone()
        };
        set(&mut dialog, 1, "");
        let straight = Preset::capture(&dialog, "Straight", &doc).unwrap();
        assert!(serde_json::to_value(&straight).unwrap().get("cb_angle").is_none());
        set(&mut dialog, 1, " 2 deg ");
        let leaning = Preset::capture(&dialog, "Leaning", &doc).unwrap();
        let saved = serde_json::to_value(&leaning).unwrap();
        assert_eq!(saved["cb_angle"], "2 deg", "{saved}");
        let read: Preset = serde_json::from_value(saved).unwrap();
        assert_eq!(read, leaning);
        assert!(read.validate_active(&doc).is_ok() && !read.same_parameters(&straight));
        straight.recall(&mut dialog).unwrap();
        assert_eq!(angle(&dialog), "", "the straight one's own wall");
        read.recall(&mut dialog).unwrap();
        assert_eq!(angle(&dialog), "2 deg");
        // Behind another hole type the text is not the hole's, and is not saved.
        set(&mut dialog, 2, "2 deg");
        assert!(serde_json::to_value(Preset::capture(&dialog, "Sunk", &doc).unwrap()).unwrap().get("cb_angle").is_none());
        for bad in ["90 deg", "-1 deg", "3 mm"] {
            set(&mut dialog, 1, bad);
            assert!(Preset::capture(&dialog, "Bad", &doc).map_or(true, |p| p.validate_active(&doc).is_err()), "{bad}");
        }
    }

    /// The same for the wall of a counterbore on the far side: its preset brings its own angle, or its
    /// straight wall, in place of the one in the dialog, and saves nothing for a straight one.
    #[test]
    fn hole_presets_keep_the_far_counterbores_wall_angle() {
        let harness = crate::scenario::Harness::new();
        let doc = Document::default();
        let mut dialog = Dialog::for_command(&harness.app, "solid.hole").unwrap();
        let mut capture = |angle: &str| {
            let Kind::Hole { opts, .. } = &mut dialog.kind else { panic!("expected Hole") };
            (opts.all, opts.far, opts.far_diameter, opts.far_depth) = (true, 1, "13 mm".into(), "4 mm".into());
            opts.far_cb_angle = angle.into();
            Preset::capture(&dialog, "Far", &doc)
        };
        let (straight, leaning) = (capture("").unwrap(), capture(" 2 deg ").unwrap());
        assert!(capture("90 deg").map_or(true, |p| p.validate_active(&doc).is_err()));
        assert_eq!(serde_json::to_value(&straight).unwrap()["far"], serde_json::json!({"type": "counterbore", "diameter": "13 mm", "depth": "4 mm"}));
        let saved = serde_json::to_value(&leaning).unwrap();
        assert_eq!(saved["far"]["cb_angle"], "2 deg", "{saved}");
        let read: Preset = serde_json::from_value(saved).unwrap();
        assert!(read.validate_active(&doc).is_ok() && !read.same_parameters(&straight));
        for (preset, angle) in [(&straight, ""), (&read, "2 deg"), (&straight, "")] {
            preset.recall(&mut dialog).unwrap();
            let Kind::Hole { opts, .. } = &dialog.kind else { panic!("expected Hole") };
            assert_eq!((opts.far, opts.far_cb_angle.as_str()), (1, angle));
        }
    }

    /// A parameter pulled in the model stands in the window as its name with its new value
    /// (#41261). The preset keeps the name, as one saved before the pull does.
    #[test]
    fn hole_presets_keep_the_name_of_a_pulled_parameter() {
        let mut harness = crate::scenario::Harness::new();
        harness.app.run("parameters.add", serde_json::json!({"name": "bore", "expression": "6 mm"})).unwrap();
        let mut dialog = Dialog::for_command(&harness.app, "solid.hole").unwrap();
        let Kind::Hole { diameter, .. } = &mut dialog.kind else { panic!("expected Hole") };
        *diameter = "10 mm".into();
        crate::hole_params::write(&mut dialog.kind, "diameter", "bore");
        let Kind::Hole { diameter, .. } = &dialog.kind else { panic!("expected Hole") };
        assert_eq!(diameter, "bore = 10 mm");
        let preset = Preset::capture(&dialog, "Named", &harness.app.session.doc).unwrap();
        assert_eq!(preset.diameter, "bore");
    }

    /// A clearance preset keeps the bolt size, the fit and a diameter typed over the table's;
    /// saved, read back and recalled, the dialog is a clearance hole again. An older preset
    /// without the field is a simple hole, and a clearance preset with a size the table lacks
    /// is refused.
    #[test]
    fn hole_presets_round_trip_a_clearance_hole() {
        let harness = crate::scenario::Harness::new();
        let doc = Document::default();
        for (size, fit, typed) in [("M4", 1, None), ("M10", 0, Some("11 mm")), ("M1.6", 2, None)] {
            let mut dialog = Dialog::for_command(&harness.app, "solid.hole").unwrap();
            let Kind::Hole { opts, .. } = &mut dialog.kind else { panic!("expected Hole") };
            opts.clearance = true;
            opts.clearance_size = size.into();
            opts.clearance_fit = fit;
            opts.clearance_diameter = typed.map(str::to_string);
            let preset = Preset::capture(&dialog, "Bolt", &doc).unwrap();
            let saved = serde_json::to_value(&preset).unwrap();
            assert_eq!(saved["clearance"]["size"], size, "{saved}");
            assert_eq!(saved["clearance"]["fit"], crate::dialogs_hole::CLEARANCE_FITS[fit].1, "{saved}");
            assert_eq!(saved["clearance"].get("diameter").and_then(serde_json::Value::as_str), typed, "{saved}");
            let read: Preset = serde_json::from_value(saved).unwrap();
            let mut fresh = Dialog::for_command(&harness.app, "solid.hole").unwrap();
            read.recall(&mut fresh).unwrap();
            let Kind::Hole { opts, .. } = &fresh.kind else { panic!("expected Hole") };
            assert!(opts.clearance && !opts.tapped);
            assert_eq!((opts.clearance_size.as_str(), opts.clearance_fit, opts.clearance_diameter.as_deref()), (size, fit, typed));
        }
        // What a clearance preset runs with is its size, fit and override, not the Simple
        // diameter hidden behind it: an unfinished edit there does not block saving, while an
        // override that is no length does.
        let mut dialog = Dialog::for_command(&harness.app, "solid.hole").unwrap();
        let Kind::Hole { diameter, opts, .. } = &mut dialog.kind else { panic!("expected Hole") };
        *diameter = "4.".into();
        opts.clearance = true;
        let hidden = Preset::capture(&dialog, "Hidden", &doc).unwrap();
        assert_eq!(hidden.validate_active(&doc), Ok(()), "the hidden diameter is not checked");
        let Kind::Hole { opts, .. } = &mut dialog.kind else { panic!("expected Hole") };
        opts.clearance_diameter = Some("0 mm".into());
        let zero = Preset::capture(&dialog, "Zero", &doc).unwrap();
        assert_eq!(zero.validate_active(&doc), Err("hole_presets.invalid_parameters"), "a zero override is refused");
        let mut older =
            serde_json::to_value(Preset::capture(&Dialog::for_command(&harness.app, "solid.hole").unwrap(), "Plain", &doc).unwrap()).unwrap();
        assert!(older.get("clearance").is_none(), "a simple hole saves no clearance: {older}");
        older["clearance"] = serde_json::json!({"size": "M7", "fit": "normal"});
        let bad: Preset = serde_json::from_value(older).unwrap();
        assert_eq!(bad.recall(&mut Dialog::for_command(&harness.app, "solid.hole").unwrap()), Err("hole_presets.invalid_parameters"));
    }

    /// #36051: a preset keeps the print allowance as typed and recalls it; one without saves no
    /// field, as a preset saved before it, and recalled it empties the row. Recalled, the preset's
    /// bolt is what OK sends, not a text parameter the dialog's hole followed before.
    #[test]
    fn hole_presets_keep_the_allowance_and_their_own_bolt() {
        let harness = crate::scenario::Harness::new();
        let doc = Document::default();
        let mut dialog = Dialog::for_command(&harness.app, "solid.hole").unwrap();
        let Kind::Hole { opts, .. } = &mut dialog.kind else { panic!("expected Hole") };
        opts.allowance = "-0.1 mm".into();
        let saved = serde_json::to_value(Preset::capture(&dialog, "Printed", &doc).unwrap()).unwrap();
        assert_eq!(saved["allowance"], "-0.1 mm", "{saved}");
        let Kind::Hole { opts, .. } = &mut dialog.kind else { panic!("expected Hole") };
        opts.allowance.clear();
        let none = serde_json::to_value(Preset::capture(&dialog, "Plain", &doc).unwrap()).unwrap();
        assert!(none.get("allowance").is_none(), "{none}");
        let mut older = none.clone();
        older.as_object_mut().unwrap().remove("allowance");
        let older: Preset = serde_json::from_value(older).unwrap();
        assert_eq!(serde_json::to_value(&older).unwrap(), none, "a preset saved before reads and saves the same");
        // Recalled onto a dialog with another allowance and a bolt it followed as a parameter.
        let mut open = Dialog::for_command(&harness.app, "solid.hole").unwrap();
        let Kind::Hole { opts, .. } = &mut open.kind else { panic!("expected Hole") };
        opts.allowance = "0.3 mm".into();
        opts.clearance_follows = Some(("screw".into(), "M4".into()));
        let printed: Preset = serde_json::from_value(saved).unwrap();
        printed.recall(&mut open).unwrap();
        let Kind::Hole { opts, .. } = &open.kind else { panic!("expected Hole") };
        assert_eq!((opts.allowance.as_str(), opts.clearance_follows.is_none()), ("-0.1 mm", true));
        let Kind::Hole { opts, .. } = &mut open.kind else { panic!("expected Hole") };
        opts.clearance_follows = Some(("screw".into(), "M4".into()));
        older.recall(&mut open).unwrap();
        let Kind::Hole { opts, .. } = &open.kind else { panic!("expected Hole") };
        assert_eq!((opts.allowance.as_str(), opts.clearance_follows.is_none()), ("", true));
        // A clearance preset of M4 recalled where the hole followed `screw` (M4 now) sends M4.
        let mut bolt = Dialog::for_command(&harness.app, "solid.hole").unwrap();
        let Kind::Hole { opts, .. } = &mut bolt.kind else { panic!("expected Hole") };
        opts.clearance = true;
        opts.clearance_size = "M4".into();
        let m4 = Preset::capture(&bolt, "M4", &doc).unwrap();
        let Kind::Hole { opts, .. } = &mut open.kind else { panic!("expected Hole") };
        opts.clearance_follows = Some(("screw".into(), "M4".into()));
        m4.recall(&mut open).unwrap();
        let Kind::Hole { opts, .. } = &open.kind else { panic!("expected Hole") };
        assert_eq!((opts.clearance, opts.clearance_size.as_str(), opts.clearance_follows.as_ref()), (true, "M4", None));
    }

    /// #36051: a preset saved from a hole whose counterbore its head sized with a gap of its own
    /// (M3, ISO 4762, `head_gap` 0.3 mm: 6.1 mm) keeps that the head sized it: recalled, OK sends
    /// the head and its gap, and the new hole's counterbore grows by the allowance (6.1 + 0.2 =
    /// 6.3 mm) as the original's does. A preset saved before reads and saves the same bytes.
    #[test]
    fn hole_presets_keep_a_head_sized_counterbore_with_its_own_gap() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", serde_json::json!({"corner": [0, 0, 0], "length": 60, "width": 20, "height": 10})).unwrap();
        let made = serde_json::json!({"position": [10, 10, 10], "clearance": "M3", "head": "ISO 4762", "head_gap": "0.3 mm", "allowance": "0.2 mm", "name": "Gap"});
        h.app.run("solid.hole", made).unwrap();
        let feature = h.app.session.doc.find_feature("Gap").unwrap().id;
        h.app.edit_feature(feature);
        h.frames(2);
        let preset = Preset::capture(h.app.dialog.as_ref().unwrap(), "Gap", &h.app.session.doc).unwrap();
        let saved = serde_json::to_value(&preset).unwrap();
        assert_eq!(saved["clearance"]["head_sized"], true, "{saved}");
        let mut older = saved.clone();
        older["clearance"].as_object_mut().unwrap().remove("head_sized");
        let older: Preset = serde_json::from_value(older.clone()).unwrap();
        assert!(serde_json::to_value(&older).unwrap()["clearance"].get("head_sized").is_none(), "a preset saved before saves the same");
        h.step(&serde_json::json!({"click": {"handle": "dialog:cancel"}})).unwrap();
        // Recalled in Edit Hole of a plain M3 hole, OK sends the head and its gap.
        h.app.run("solid.hole", serde_json::json!({"position": [40, 10, 10], "clearance": "M3", "allowance": "0.2 mm", "name": "Plain"})).unwrap();
        let plain = h.app.session.doc.find_feature("Plain").unwrap().id;
        h.app.edit_feature(plain);
        h.frames(2);
        preset.recall(h.app.dialog.as_mut().unwrap()).unwrap();
        let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let p = &commands[0].1["params"];
        assert!(p["head_gap"] == "0.3 mm" && p.get("cb_diameter").is_none(), "{p}");
        h.step(&serde_json::json!({"click": {"handle": "dialog:cancel"}})).unwrap();
        for (cmd, p) in commands {
            h.app.run(&cmd, p).unwrap();
        }
        let r = h.app.run("inspect.holes", serde_json::json!({})).unwrap();
        let recess: Vec<f64> =
            r["holes"].as_array().unwrap().iter().map(|h| (h["counterbore"]["diameter"].as_f64().unwrap() * 1e3).round() / 1e3).collect();
        assert_eq!(recess, [6.3, 6.3], "{r}");
    }

    /// #36051: a preset of a counterbore sized to the M3 head with a `head_gap` parameter (`gap`,
    /// 0.3 mm, allowance 0.2 mm: 6.3 mm) recalled for a new hole and in a plain hole's Edit Hole
    /// sends the gap as the parameter: their counterbores are 6.3 mm too, and all follow `gap`
    /// (0.5 mm: 6.7 mm).
    #[test]
    fn hole_presets_recall_a_head_gap_parameter() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("parameters.add", serde_json::json!({"name": "gap", "expression": "0.3 mm"})).unwrap();
        h.app.run("solid.box", serde_json::json!({"corner": [0, 0, 0], "length": 60, "width": 20, "height": 10})).unwrap();
        let made = serde_json::json!({"position": [10, 10, 10], "clearance": "M3", "head": "ISO 4762", "head_gap": "gap", "allowance": "0.2 mm", "name": "Gap"});
        h.app.run("solid.hole", made).unwrap();
        let plain = serde_json::json!({"position": [25, 10, 10], "clearance": "M3", "allowance": "0.2 mm", "name": "Plain"});
        h.app.run("solid.hole", plain).unwrap();
        let feature = h.app.session.doc.find_feature("Gap").unwrap().id;
        h.app.edit_feature(feature);
        h.frames(2);
        let preset = Preset::capture(h.app.dialog.as_ref().unwrap(), "Gap", &h.app.session.doc).unwrap();
        h.step(&serde_json::json!({"click": {"handle": "dialog:cancel"}})).unwrap();
        let mut fresh = Dialog::for_command(&h.app, "solid.hole").unwrap();
        preset.recall(&mut fresh).unwrap();
        fresh.inputs[0].items = vec![solidcraft_engine::Sel::Face { body: String::new(), index: 0, point: cad_values::Vec3::new(40.0, 10.0, 10.0) }];
        let commands = crate::dialogs::apply_commands(&h.app, &fresh).unwrap();
        let sent = commands[0].1.get("params").unwrap_or(&commands[0].1).clone();
        assert!(sent["head_gap"] == "gap" && sent.get("cb_diameter").is_none(), "{sent}");
        let plain = h.app.session.doc.find_feature("Plain").unwrap().id;
        h.app.edit_feature(plain);
        h.frames(2);
        preset.recall(h.app.dialog.as_mut().unwrap()).unwrap();
        let edited = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        h.step(&serde_json::json!({"click": {"handle": "dialog:cancel"}})).unwrap();
        for (cmd, p) in commands.into_iter().chain(edited) {
            h.app.run(&cmd, p).unwrap();
        }
        let recesses = |h: &mut crate::scenario::Harness| {
            let r = h.app.run("inspect.holes", serde_json::json!({})).unwrap();
            r["holes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|h| (h["counterbore"]["diameter"].as_f64().unwrap_or(0.0) * 1e3).round() / 1e3)
                .collect::<Vec<f64>>()
        };
        assert_eq!(recesses(&mut h), [6.3, 6.3, 6.3]);
        h.app.run("parameters.change", serde_json::json!({"name": "gap", "expression": "0.5 mm"})).unwrap();
        assert_eq!(recesses(&mut h), [6.7, 6.7, 6.7], "all follow `gap`");
    }

    /// #36051: a preset of a countersink sized to ISO 10642's head (M6, allowance 0.2 mm) keeps the
    /// head, with the default gap (14.44 + 0.2 = 14.64 mm) and with one of its own (0.3 mm: 14.04 +
    /// 0.2 = 14.24 mm): recalled, the new hole's countersink grows as the original's does.
    #[test]
    fn hole_presets_keep_a_head_sized_countersink() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", serde_json::json!({"corner": [0, 0, 0], "length": 90, "width": 20, "height": 10})).unwrap();
        let sunk = |x: f64, name: &str, more: serde_json::Value| {
            let mut p = serde_json::json!({"position": [x, 10, 10], "clearance": "M6", "head": "ISO 10642", "allowance": "0.2 mm", "name": name});
            for (k, v) in more.as_object().unwrap() {
                p[k] = v.clone();
            }
            p
        };
        h.app.run("solid.hole", sunk(10.0, "Sunk", serde_json::json!({}))).unwrap();
        h.app.run("solid.hole", sunk(30.0, "SunkGap", serde_json::json!({"head_gap": "0.3 mm"}))).unwrap();
        for (x, name) in [(50, "Plain"), (70, "PlainGap")] {
            h.app.run("solid.hole", serde_json::json!({"position": [x, 10, 10], "clearance": "M6", "allowance": "0.2 mm", "name": name})).unwrap();
        }
        let mut presets = Vec::new();
        for name in ["Sunk", "SunkGap"] {
            let feature = h.app.session.doc.find_feature(name).unwrap().id;
            h.app.edit_feature(feature);
            h.frames(2);
            let preset = Preset::capture(h.app.dialog.as_ref().unwrap(), name, &h.app.session.doc).unwrap();
            let saved = serde_json::to_value(&preset).unwrap();
            assert_eq!(saved["clearance"]["head"], "ISO 10642", "{saved}");
            presets.push(preset);
            h.step(&serde_json::json!({"click": {"handle": "dialog:cancel"}})).unwrap();
        }
        for (name, preset) in ["Plain", "PlainGap"].into_iter().zip(&presets) {
            let feature = h.app.session.doc.find_feature(name).unwrap().id;
            h.app.edit_feature(feature);
            h.frames(2);
            preset.recall(h.app.dialog.as_mut().unwrap()).unwrap();
            let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
            h.step(&serde_json::json!({"click": {"handle": "dialog:cancel"}})).unwrap();
            for (cmd, p) in commands {
                h.app.run(&cmd, p).unwrap();
            }
        }
        let r = h.app.run("inspect.holes", serde_json::json!({})).unwrap();
        let mut sinks: Vec<(i64, f64)> = r["holes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| (h["center"][0].as_f64().unwrap().round() as i64, (h["countersink"]["diameter"].as_f64().unwrap_or(0.0) * 1e3).round() / 1e3))
            .collect();
        sinks.sort_by_key(|s| s.0);
        assert_eq!(sinks, [(10, 14.64), (30, 14.24), (50, 14.64), (70, 14.24)], "{r}");
    }

    /// A clearance counterbore sized to a cap screw's head keeps the head (the command's
    /// `head`) and its counterbore sizes: recalled, the head comes back and the sizes are not
    /// filled again over the preset's. A head that is not in the list is refused, and a preset
    /// without a clearance recalls no head.
    #[test]
    fn hole_presets_round_trip_a_clearance_counterbore_head() {
        let harness = crate::scenario::Harness::new();
        let doc = Document::default();
        let mut dialog = Dialog::for_command(&harness.app, "solid.hole").unwrap();
        let Kind::Hole { kind, cb_diameter, cb_depth, opts, .. } = &mut dialog.kind else { panic!("expected Hole") };
        *kind = 1;
        *cb_diameter = "8 mm".into();
        *cb_depth = "6 mm".into();
        opts.clearance = true;
        opts.clearance_size = "M4".into();
        opts.head = 2;
        let saved = serde_json::to_value(Preset::capture(&dialog, "Button", &doc).unwrap()).unwrap();
        assert_eq!(saved["clearance"]["head"], "ISO 7380-1", "{saved}");
        let read: Preset = serde_json::from_value(saved.clone()).unwrap();
        let mut fresh = Dialog::for_command(&harness.app, "solid.hole").unwrap();
        read.recall(&mut fresh).unwrap();
        let Kind::Hole { cb_depth, opts, .. } = &fresh.kind else { panic!("expected Hole") };
        assert_eq!((opts.head, cb_depth.as_str()), (2, "6 mm"));
        assert_eq!(opts.head_filled, Some((2, "M4".to_string())), "the preset's sizes count as filled");
        let mut odd = saved;
        odd["clearance"]["head"] = serde_json::json!("DIN 912");
        let bad: Preset = serde_json::from_value(odd).unwrap();
        assert_eq!(bad.recall(&mut Dialog::for_command(&harness.app, "solid.hole").unwrap()), Err("hole_presets.invalid_parameters"));
        let plain = Preset::capture(&Dialog::for_command(&harness.app, "solid.hole").unwrap(), "Plain", &doc).unwrap();
        let mut headed = Dialog::for_command(&harness.app, "solid.hole").unwrap();
        let Kind::Hole { opts, .. } = &mut headed.kind else { panic!("expected Hole") };
        opts.head = 1;
        plain.recall(&mut headed).unwrap();
        let Kind::Hole { opts, .. } = &headed.kind else { panic!("expected Hole") };
        assert_eq!((opts.head, opts.head_filled.as_ref()), (0, None));
    }

    /// A tapped preset keeps the thread's form and options: an Rc and an NPT size, modelled,
    /// with a typed fade length or ISO 3508's short runout, and a square end; saved, read back
    /// and recalled into a fresh dialog, each comes back as it was captured.
    #[test]
    fn hole_presets_round_trip_modelled_taper_threads_and_their_ends() {
        use crate::dialogs_thread::Ease;
        use solidcraft_engine::doc::thread_forms::ThreadHand;
        let harness = crate::scenario::Harness::new();
        let doc = Document::default();
        for (thread, modeled, ease, saved) in [
            ("Rc 1/2", true, Ease { fade: true, length: "1.5 mm".into(), short: false }, Some("1.5 mm")),
            ("1/2-14 NPT", true, Ease { fade: true, length: String::new(), short: true }, Some("short")),
            ("Rc 3/4", true, Ease::default(), None),
            ("G 1/4", false, Ease::default(), None),
        ] {
            let mut dialog = Dialog::for_command(&harness.app, "solid.hole").unwrap();
            let Kind::Hole { opts, .. } = &mut dialog.kind else { panic!("expected Hole") };
            opts.tapped = true;
            opts.thread = thread.into();
            opts.hand = ThreadHand::Left;
            opts.thread_full_depth = false;
            opts.thread_depth = "8 mm".into();
            opts.modeled = modeled;
            opts.ease_out = ease.clone();
            // An Rc 1/2 drilled 18 mm, inside its 17.806 to 18.631 mm: from its minor diameter at
            // its small end (ISO 7-1: 18.631 - 13.2/16 = 17.806 mm), its drill, to its minor
            // diameter at the gauge plane (ISO 7-1: 18.631 mm).
            opts.drill = (thread == "Rc 1/2").then(|| "18 mm".to_string());
            let captured = opts.clone();
            let preset = Preset::capture(&dialog, "Pipe", &doc).unwrap();
            let row = serde_json::to_value(&preset).unwrap();
            assert_eq!(row["thread_options"].get("ease_out").and_then(|v| v.as_str()), saved, "{thread}: {row}");
            assert_eq!(row["thread_options"].get("modeled").is_some(), modeled, "{thread}: {row}");
            let read: Preset = serde_json::from_value(row).unwrap();
            assert_eq!(read, preset);
            read.validate_active(&doc).unwrap_or_else(|e| panic!("{thread}: {e}"));
            let mut fresh = Dialog::for_command(&harness.app, "solid.hole").unwrap();
            read.recall(&mut fresh).unwrap();
            let Kind::Hole { opts, .. } = &fresh.kind else { panic!("expected Hole") };
            assert_eq!(
                (&opts.thread, opts.hand, opts.thread_full_depth, &opts.thread_depth, opts.modeled, &opts.ease_out, &opts.drill),
                (&captured.thread, captured.hand, false, &captured.thread_depth, modeled, &ease, &captured.drill),
                "{thread}"
            );
        }
        // A runout without a modelled thread is no preset's.
        let mut dialog = Dialog::for_command(&harness.app, "solid.hole").unwrap();
        let Kind::Hole { opts, .. } = &mut dialog.kind else { panic!("expected Hole") };
        opts.tapped = true;
        opts.thread = "M8".into();
        let mut preset = Preset::capture(&dialog, "Square", &doc).unwrap();
        preset.thread_options.ease_out = Some("standard".into());
        assert!(preset.validate().is_err());
        // A drill outside the size's range is no preset to recall.
        preset.thread_options.ease_out = None;
        preset.thread_options.drill = Some("7.5 mm".into());
        assert!(preset.validate().is_ok() && preset.validate_active(&doc).is_err(), "M8 takes 6.647 to 6.8 mm");
    }

    /// Pending rename and delete are bound to the record snapshot captured when they opened: if
    /// another tab replaces the entry under the same name, the pending action refuses (#33554).
    #[test]
    fn pending_rename_and_delete_refuse_a_replaced_hole_preset() {
        let harness = crate::scenario::Harness::new();
        let doc = Document::default();
        let mut d1 = Dialog::for_command(&harness.app, "solid.hole").unwrap();
        let Kind::Hole { diameter, .. } = &mut d1.kind else { panic!("expected Hole") };
        *diameter = "4 mm".into();
        let mut d2 = Dialog::for_command(&harness.app, "solid.hole").unwrap();
        let Kind::Hole { diameter, .. } = &mut d2.kind else { panic!("expected Hole") };
        *diameter = "8 mm".into();
        let mut library = Library::default();
        library.save(&d1, "Bolt", &doc).unwrap();
        let snapshot = serde_json::to_value(&library.0[0]).unwrap();
        // Another tab deletes "Bolt" and saves a different preset under the same name.
        library.0.clear();
        library.save(&d2, "Bolt", &doc).unwrap();
        assert_eq!(library.rename_matching("Bolt", "Renamed", Some(&snapshot)), Err("hole_presets.missing"));
        assert!(library.find("Bolt").is_some() && library.find("Renamed").is_none());
        assert!(!crate::tool_form::presets::same_record(&library.0[0], &snapshot));
    }
}
