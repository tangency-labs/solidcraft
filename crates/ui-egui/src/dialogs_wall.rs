//! The thin wall of the Extrude, Revolve and Sweep windows: a wall along sketch curves, or along
//! the outlines of areas, as the profile. The three windows share its fields, what they pick with
//! it and the parameters they send, so a wall is set up the same way in each.

use serde_json::{Value, json};
use solidcraft_engine::doc::{FeatureKind, SketchId, ThinSide, ThinWall, WallCorners, WallEnds};
use solidcraft_engine::{Sel, Session};

use crate::SolveApp;
use crate::dialogs::{Dialog, EXTRUDE_ACCEPT, extrude_tip, length_default, picks_sketch, sels};
use crate::selection::{Accept, CURVES, PROFILES, SelInput, SelectionExt as _};
use crate::tool_form::Field;

/// What the first input picks for a wall: areas or curves.
const THIN_ACCEPT: Accept = PROFILES | CURVES;
/// Its label then.
const THIN_LABEL: &str = "Profiles/Curves";
/// Where the wall lies, as the commands name it, and the labels.
const SIDES: [&str; 4] = ["center", "inside", "outside", "two_sides"];
const SIDE_LABELS: [&str; 4] = ["Center", "Inside", "Outside", "Two Sides"];
/// The wall's free ends, as the commands name them, and the labels.
const ENDS: [&str; 2] = ["square", "round"];
const END_LABELS: [&str; 2] = ["ui.extrude_wall_ends.square", "ui.extrude_wall_ends.round"];
/// The wall's corners, as the commands name them, and the labels.
const CORNERS: [&str; 2] = ["mitre", "round"];
const CORNER_LABELS: [&str; 2] = ["ui.extrude_wall_corners.mitre", "ui.extrude_wall_corners.round"];

/// The wall's fields as a window holds them.
#[derive(Clone, Debug, PartialEq)]
pub struct WallOpts {
    /// A thin wall is the profile, not the areas or the face themselves.
    pub on: bool,
    /// The wall thickness (inside, with Two Sides).
    pub thickness: String,
    /// The thickness outside, with Two Sides.
    pub outside: String,
    /// Wall location: an index into [`SIDES`].
    side: usize,
    /// The wall's free ends: an index into [`ENDS`].
    ends: usize,
    /// The wall's corners: an index into [`CORNERS`].
    corners: usize,
}

impl WallOpts {
    /// No wall, with the values one starts from.
    pub(crate) fn new(s: &Session) -> Self {
        WallOpts { on: false, thickness: length_default(s, "2"), outside: length_default(s, "1"), side: 0, ends: 0, corners: 0 }
    }

    /// The wall `thin` of a saved feature, if it has one.
    pub(crate) fn of(s: &Session, thin: Option<&ThinWall>) -> Self {
        let Some(t) = thin else { return WallOpts::new(s) };
        WallOpts {
            on: true,
            thickness: t.thickness.to_string(),
            outside: t.thickness2.as_deref().map(str::to_string).unwrap_or_else(|| length_default(s, "1")),
            side: SIDES.iter().position(|w| ThinSide::parse(w) == Some(t.side)).unwrap_or(0),
            ends: ENDS.iter().position(|w| WallEnds::parse(w) == Some(t.ends)).unwrap_or(0),
            corners: CORNERS.iter().position(|w| WallCorners::parse(w) == Some(t.corners)).unwrap_or(0),
        }
    }

    /// The rows of the wall under `label`, its on and off switch, for `d`'s first input as picked.
    pub(crate) fn fields<'a>(&'a mut self, label: &'a str, tips: &'a Tips, open_ends: bool) -> Vec<Field<'a>> {
        let (on, second) = (self.on, self.side == 3);
        let mut fields = vec![Field::toggle("thin", label, &mut self.on).with_help(&tips.thin)];
        if on {
            fields.extend([
                Field::choice("ex_wall", "Wall Location", &mut self.side, &SIDE_LABELS).with_help(&tips.location),
                Field::positive("wall", "Wall Thickness", &mut self.thickness, "").with_help(&tips.thickness),
            ]);
            if second {
                fields.push(Field::positive("wall2", "Thickness Outside", &mut self.outside, "").with_help(&tips.outside));
            }
            if open_ends {
                fields.push(Field::choice("ex_wall_ends", "ui.extrude_wall_ends", &mut self.ends, &END_LABELS).with_help(&tips.ends));
            }
            fields.push(Field::choice("ex_wall_corners", "ui.extrude_wall_corners", &mut self.corners, &CORNER_LABELS).with_help(&tips.corners));
        }
        fields
    }

    /// The parameters of the wall along `d`'s first input: its sketch, the curves or the areas it
    /// follows, and its section, ends and corners.
    pub(crate) fn params(&self, app: &SolveApp, d: &Dialog) -> Result<Value, String> {
        let picks = sels(d, 0);
        if picks.is_empty() {
            return Err("select curves or profiles first".into());
        }
        // Areas of one sketch alone: the wall follows their outline, the pieces of the curves
        // that bound them, and the feature keeps the areas as its pick (#29484).
        let areas = picks.profiles();
        let one_sketch_of_areas = areas.len() == picks.len() && areas.iter().all(|(id, _)| areas.first().is_some_and(|(first, _)| first == id));
        // A whole sketch: every curve drawn in it, as the command takes them.
        let whole = picks.iter().find_map(|x| if let Sel::Feature { id } = x { Some(*id) } else { None });
        let mut p = match (whole, areas.first()) {
            (Some(sketch), _) => json!({ "sketch": sketch }),
            (None, Some((sketch, _))) if one_sketch_of_areas => {
                json!({"sketch": sketch, "profiles": areas.iter().map(|(_, index)| index).collect::<Vec<_>>()})
            }
            _ => along_curves(app, d)?,
        };
        p["thin"] = json!(true);
        p["thickness"] = json!(self.thickness);
        p["side"] = json!(SIDES.get(self.side).copied().unwrap_or("center"));
        if self.side == 3 {
            p["thickness2"] = json!(self.outside);
        }
        if self.ends != 0 && open_ends(picks) {
            p["wall_ends"] = json!(ENDS.get(self.ends));
        }
        if self.corners != 0 {
            p["wall_corners"] = json!(CORNERS.get(self.corners));
        }
        Ok(p)
    }
}

/// The help of the wall's rows, made before the rows that show it.
pub(crate) struct Tips {
    thin: String,
    location: String,
    thickness: String,
    outside: String,
    ends: String,
    corners: String,
}

impl Tips {
    /// `label` is the wall's switch.
    pub(crate) fn new(label: &str) -> Self {
        Tips {
            thin: extrude_tip(label, tr!("ui.extrude_thin_tip")),
            location: extrude_tip("Wall Location", tr!("ui.extrude_location_tip")),
            thickness: extrude_tip("Wall Thickness", tr!("ui.extrude_wall_tip")),
            outside: extrude_tip("Thickness Outside", tr!("ui.extrude_outside_tip")),
            ends: extrude_tip("ui.extrude_wall_ends", tr!("ui.extrude_wall_ends_tip")),
            corners: extrude_tip("ui.extrude_wall_corners", tr!("ui.extrude_wall_corners_tip")),
        }
    }
}

/// Whether a window offers (and sends) the free ends of a wall along `picks`: not along the
/// outlines of areas alone, which are closed.
pub(crate) fn open_ends(picks: &[Sel]) -> bool {
    picks.is_empty() || picks.iter().any(|pick| !matches!(pick, Sel::Profile { .. }))
}

/// Switches a window's first input between areas and faces under `label`, and (thin) areas and
/// curves; picks the other kind doesn't take are dropped.
pub(crate) fn set_thin(inputs: &mut [SelInput], thin: bool, label: &'static str) {
    if let Some(input) = inputs.first_mut() {
        input.accept = if thin { THIN_ACCEPT } else { EXTRUDE_ACCEPT };
        input.label = if thin { THIN_LABEL } else { label };
        input.items.retain(|x| match x {
            // A Revolve also takes a whole sketch, which its axis line may close.
            Sel::Profile { .. } | Sel::Feature { .. } => true,
            Sel::SketchCurve { .. } => thin,
            Sel::Face { .. } => !thin,
            _ => false,
        });
    }
}

/// Fills a window's first input from a saved feature on `sketch`: a wall along curves with those
/// curves, one along areas' outline (#29484) and a feature without a wall with the areas.
pub(crate) fn refill(s: &Session, d: &mut Dialog, sketch: SketchId, areas: Vec<usize>, thin: Option<&ThinWall>, label: &'static str) {
    if thin.is_some() {
        set_thin(&mut d.inputs, true, label);
    }
    if let Some(input) = d.inputs.first_mut() {
        input.items = match thin.filter(|thin| !thin.outline) {
            Some(thin) => thin.curves.iter().map(|id| crate::selection::curve_pick(id, sketch.0, s.active_sketch)).collect(),
            None => areas.into_iter().map(|index| Sel::Profile { sketch: sketch.0, index }).collect(),
        };
    }
}

/// The picked curves, and the outlines (outer and holes) of picked areas, with the sketch they
/// are all in.
fn along_curves(app: &SolveApp, d: &Dialog) -> Result<Value, String> {
    let s = &app.session;
    let st = crate::open_meshing::session_world(s);
    let picks = sels(d, 0);
    let mut curves = picks.curve_ids();
    let mut sketch = None;
    for x in picks {
        if let Sel::Profile { sketch: id, index } = x
            && let Some(p) = st.sketch(*id).and_then(|ss| ss.profiles.get(*index))
        {
            sketch = Some(*id);
            curves.extend(p.curve_ids());
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    curves.retain(|c| seen.insert(c.clone()));
    // A picked area's sketch, or the edited feature's, when it has every curve.
    let edited = d.editing.and_then(|(id, _)| s.doc.feature(id)).and_then(|f| match f.kind {
        FeatureKind::Extrude { sketch, .. } | FeatureKind::Revolve { sketch, .. } | FeatureKind::Sweep { sketch, .. } => Some(sketch.0),
        _ => None,
    });
    let has_all = |id: u64| curves.iter().all(|c| st.sketch(id).is_some_and(|ss| ss.sketch.curve_index(c).is_some()));
    let sketch = match sketch.or(edited) {
        Some(id) if has_all(id) => id,
        _ => picks_sketch(app, picks, None).ok_or("the curves must be in one sketch")?,
    };
    Ok(json!({"sketch": sketch, "curves": curves}))
}
