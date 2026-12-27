//! A theme's accent option: curated swatches, an optional Custom hue and vividness, and the rules
//! that keep every choice legible. Every theme has it by default; a theme opts out with
//! `{"id": "accent", "type": "none"}` or overrides any part with `{"id": "accent", "type": "accent", ...}`.
//! The solver and the derivation of the accent family live in `solidcraft_theme`.
use std::collections::BTreeMap;
use std::sync::OnceLock;

use egui::Color32;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use solidcraft_theme::{AccentRecipe, Reach, Tokens};

use crate::theme_files::{
    OptionDef, OptionKind, OptionValue, keys, parse_color, slot, take_f32, take_opt_f32, take_opt_str, take_opt_value_map, take_str,
};

/// The reserved option id.
pub const ACCENT: &str = "accent";
/// Most swatches an accent offers.
pub const MAX_SWATCHES: usize = 8;

/// One curated choice. A bare colour is a seed through the recipe and `"own"` keeps the theme as
/// it is; a hue and vividness are solved on the theme's surfaces; an object adds overlays that win
/// over the recipe for that swatch.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum AccentSwatch {
    Plain(String),
    Hue {
        hue: f32,
        vividness: f32,
    },
    Full {
        colour: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        colors: BTreeMap<String, Value>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        icon_palette: BTreeMap<String, Value>,
    },
}

impl<'de> Deserialize<'de> for AccentSwatch {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::from_json_value(Value::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

impl AccentSwatch {
    #[inline(never)]
    fn from_json_value(v: Value) -> Result<Self, String> {
        match v {
            Value::String(s) => Ok(Self::Plain(s)),
            Value::Object(mut m) => {
                if m.contains_key("hue") && m.contains_key("vividness") {
                    Ok(Self::Hue { hue: take_f32(&mut m, "hue")?, vividness: take_f32(&mut m, "vividness")? })
                } else {
                    Ok(Self::Full {
                        colour: take_str(&mut m, "colour")?,
                        colors: take_opt_value_map(&mut m, "colors")?,
                        icon_palette: take_opt_value_map(&mut m, "icon_palette")?,
                    })
                }
            }
            _ => Err("data did not match any variant of untagged enum AccentSwatch".to_owned()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HueVividness {
    pub hue: f32,
    pub vividness: f32,
}

impl HueVividness {
    fn from_json_map(m: &mut serde_json::Map<String, Value>) -> Result<Self, String> {
        Ok(Self { hue: take_f32(m, "hue")?, vividness: take_f32(m, "vividness")? })
    }
}

#[inline(never)]
fn take_opt_f32_pair(m: &mut serde_json::Map<String, Value>, key: &str) -> Result<Option<[f32; 2]>, String> {
    match m.remove(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(arr)) if arr.len() == 2 => {
            let a = arr[0].as_f64().ok_or_else(|| format!("expected number in `{key}`"))? as f32;
            let b = arr[1].as_f64().ok_or_else(|| format!("expected number in `{key}`"))? as f32;
            Ok(Some([a, b]))
        }
        Some(_) => Err(format!("expected 2-element number array for `{key}`")),
    }
}

#[inline(never)]
fn take_opt_f64(m: &mut serde_json::Map<String, Value>, key: &str) -> Result<Option<f64>, String> {
    match m.remove(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n.as_f64().map(Some).ok_or_else(|| format!("expected number for `{key}`")),
        Some(_) => Err(format!("expected number for `{key}`")),
    }
}

#[inline(never)]
fn take_opt_string_vec(m: &mut serde_json::Map<String, Value>, key: &str) -> Result<Option<Vec<String>>, String> {
    match m.remove(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for v in arr {
                let Value::String(s) = v else {
                    return Err(format!("expected string in `{key}`"));
                };
                out.push(s);
            }
            Ok(Some(out))
        }
        Some(_) => Err(format!("expected array of strings for `{key}`")),
    }
}

/// The Custom button's limits: `hue` is a span in degrees that may wrap past 360, `vividness` a
/// percentage range, `lightness` the OKLCH band the solver may use (never user-editable).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AccentCustom {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hue: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vividness: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lightness: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<HueVividness>,
}

impl AccentCustom {
    #[inline(never)]
    fn from_json_map(m: &mut serde_json::Map<String, Value>) -> Result<Self, String> {
        let hue = take_opt_f32_pair(m, "hue")?;
        let vividness = take_opt_f32_pair(m, "vividness")?;
        let lightness = take_opt_f32_pair(m, "lightness")?;
        let default = match m.remove("default") {
            None | Some(Value::Null) => None,
            Some(Value::Object(mut dm)) => Some(HueVividness::from_json_map(&mut dm)?),
            Some(_) => return Err("expected object for `default`".to_owned()),
        };
        Ok(Self { hue, vividness, lightness, default })
    }
}

/// `true` (the default limits), `false` (no Custom button) or limits.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum CustomSetting {
    Offered(bool),
    Limits(AccentCustom),
}

impl<'de> Deserialize<'de> for CustomSetting {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::from_json_value(Value::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

impl CustomSetting {
    #[inline(never)]
    fn from_json_value(v: Value) -> Result<Self, String> {
        match v {
            Value::Bool(b) => Ok(Self::Offered(b)),
            Value::Object(mut m) => Ok(Self::Limits(AccentCustom::from_json_map(&mut m)?)),
            _ => Err("data did not match any variant of untagged enum CustomSetting".to_owned()),
        }
    }
}

/// The fresh install's choice: a swatch position or `"custom"`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum AccentDefault {
    Swatch(u32),
    Named(String),
}

impl<'de> Deserialize<'de> for AccentDefault {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::from_json_value(Value::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

impl AccentDefault {
    #[inline(never)]
    fn from_json_value(v: Value) -> Result<Self, String> {
        match v {
            Value::Number(n) => {
                let Some(idx) = n.as_u64().and_then(|u| u32::try_from(u).ok()) else {
                    return Err("expected u32 for AccentDefault::Swatch".to_owned());
                };
                Ok(Self::Swatch(idx))
            }
            Value::String(s) => Ok(Self::Named(s)),
            _ => Err("data did not match any variant of untagged enum AccentDefault".to_owned()),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AccentRecipeSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soft: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_lift: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_accent: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AccentFloors {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<f64>,
}

/// An accent declaration; every omitted field takes the app's default.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct AccentSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swatches: Option<Vec<AccentSwatch>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom: Option<CustomSetting>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<AccentDefault>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reach: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe: Option<AccentRecipeSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pin: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floors: Option<AccentFloors>,
}

impl<'de> Deserialize<'de> for AccentSpec {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let Value::Object(mut m) = Value::deserialize(deserializer)? else {
            return Err(serde::de::Error::custom("expected map for AccentSpec"));
        };
        Self::from_json_map(&mut m).map_err(serde::de::Error::custom)
    }
}

impl AccentSpec {
    #[inline(never)]
    pub(crate) fn from_json_map(m: &mut serde_json::Map<String, Value>) -> Result<Self, String> {
        let swatches = match m.remove("swatches") {
            None | Some(Value::Null) => None,
            Some(Value::Array(arr)) => {
                let mut out = Vec::with_capacity(arr.len());
                for item in arr {
                    out.push(AccentSwatch::from_json_value(item)?);
                }
                Some(out)
            }
            Some(_) => return Err("expected array for `swatches`".to_owned()),
        };
        let custom = match m.remove("custom") {
            None | Some(Value::Null) => None,
            Some(v) => Some(CustomSetting::from_json_value(v)?),
        };
        let default = match m.remove("default") {
            None | Some(Value::Null) => None,
            Some(v) => Some(AccentDefault::from_json_value(v)?),
        };
        let reach = take_opt_string_vec(m, "reach")?;
        let recipe = match m.remove("recipe") {
            None | Some(Value::Null) => None,
            Some(Value::Object(mut rm)) => Some(AccentRecipeSpec {
                soft: take_opt_f32(&mut rm, "soft")?,
                edge_lift: take_opt_f32(&mut rm, "edge_lift")?,
                on_accent: take_opt_str(&mut rm, "on_accent")?,
            }),
            Some(_) => return Err("expected object for `recipe`".to_owned()),
        };
        let pin = take_opt_string_vec(m, "pin")?.unwrap_or_default();
        let floors = match m.remove("floors") {
            None | Some(Value::Null) => None,
            Some(Value::Object(mut fm)) => Some(AccentFloors { text: take_opt_f64(&mut fm, "text")?, mark: take_opt_f64(&mut fm, "mark")? }),
            Some(_) => return Err("expected object for `floors`".to_owned()),
        };
        Ok(Self { swatches, custom, default, reach, recipe, pin, floors })
    }
}

/// The Custom control's limits for one theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CustomLimits {
    pub hue: (f32, f32),
    pub vividness: (f32, f32),
    pub lightness: (f32, f32),
    pub default: HueVividness,
}

impl CustomLimits {
    /// The hue inside the span (which may wrap past 360), or the span's nearer end.
    pub fn clamp_hue(&self, hue: f32) -> f32 {
        let hue = hue.rem_euclid(360.0);
        let (from, to) = self.hue;
        let width = (to - from).rem_euclid(360.0);
        let width = if width == 0.0 && to != from { 360.0 } else { width };
        let offset = (hue - from).rem_euclid(360.0);
        if offset <= width {
            return hue;
        }
        // Outside: whichever end is nearer along the circle.
        if offset - width < 360.0 - offset { to.rem_euclid(360.0) } else { from.rem_euclid(360.0) }
    }

    pub fn clamp(&self, value: HueVividness) -> HueVividness {
        HueVividness { hue: self.clamp_hue(value.hue), vividness: value.vividness.clamp(self.vividness.0, self.vividness.1) }
    }
}

const FAMILIES: [(&str, Reach); 6] = [
    ("controls", Reach::CONTROLS),
    ("selection", Reach::SELECTION),
    ("viewport", Reach::VIEWPORT),
    ("logo", Reach::LOGO),
    ("icons", Reach::ICONS),
    ("file", Reach::FILE),
];

fn default_swatches() -> Vec<AccentSwatch> {
    let hue = |hue, vividness| AccentSwatch::Hue { hue, vividness };
    vec![AccentSwatch::Plain("own".into()), hue(0.0, 0.0), hue(250.0, 55.0), hue(190.0, 55.0), hue(145.0, 55.0), hue(300.0, 55.0)]
}

fn pair(v: [f32; 2]) -> (f32, f32) {
    (v[0], v[1])
}

impl AccentSpec {
    pub fn swatch_list(&self) -> Vec<AccentSwatch> {
        self.swatches.clone().unwrap_or_else(default_swatches)
    }

    fn custom_setting(&self) -> Option<AccentCustom> {
        match &self.custom {
            None | Some(CustomSetting::Offered(true)) => Some(AccentCustom::default()),
            Some(CustomSetting::Offered(false)) => None,
            Some(CustomSetting::Limits(limits)) => Some(limits.clone()),
        }
    }

    /// The Custom button's limits, or `None` for a swatches-only theme.
    pub fn custom_limits(&self, dark: bool) -> Option<CustomLimits> {
        let custom = self.custom_setting()?;
        let hue = custom.hue.map_or((0.0, 360.0), pair);
        let vividness = custom.vividness.map_or((0.0, 100.0), pair);
        let lightness = custom.lightness.map_or(if dark { (0.66, 0.84) } else { (0.42, 0.60) }, pair);
        let mut limits = CustomLimits { hue, vividness, lightness, default: HueVividness { hue: 0.0, vividness: 0.0 } };
        let middle = {
            let width = (hue.1 - hue.0).rem_euclid(360.0);
            let width = if width == 0.0 && hue.1 != hue.0 { 360.0 } else { width };
            HueVividness { hue: (hue.0 + width / 2.0).rem_euclid(360.0), vividness: (vividness.0 + vividness.1) / 2.0 }
        };
        limits.default = limits.clamp(custom.default.unwrap_or(middle));
        Some(limits)
    }

    pub fn reach(&self) -> Reach {
        match &self.reach {
            None => Reach::ALL,
            Some(names) => names.iter().filter_map(|n| FAMILIES.iter().find(|(f, _)| f == n)).fold(Reach::NONE, |all, (_, r)| all.with(*r)),
        }
    }

    pub fn floors(&self) -> (f64, f64) {
        let floors = self.floors.clone().unwrap_or_default();
        (floors.text.unwrap_or(4.5).max(4.5), floors.mark.unwrap_or(3.0).max(3.0))
    }

    pub fn recipe(&self) -> AccentRecipe {
        let spec = self.recipe.clone().unwrap_or_default();
        AccentRecipe {
            soft: spec.soft,
            edge_lift: spec.edge_lift.unwrap_or(0.10),
            dark_on_accent: match spec.on_accent.as_deref() {
                Some("dark") => Some(true),
                Some("light") => Some(false),
                _ => None,
            },
            reach: self.reach(),
            text_floor: self.floors().0,
        }
    }

    /// The choice a fresh install gets.
    pub fn default_value(&self, dark: bool) -> OptionValue {
        let count = self.swatch_list().len();
        match &self.default {
            Some(AccentDefault::Named(name)) if name == "custom" => {
                self.custom_limits(dark).map_or(OptionValue::Num(0.0), |l| OptionValue::Accent { hue: l.default.hue, vividness: l.default.vividness })
            }
            Some(AccentDefault::Swatch(i)) if (*i as usize) < count => OptionValue::Num(*i as f32),
            _ => OptionValue::Num(0.0),
        }
    }

    /// The saved value made safe: a position past the list, a non-finite number, Custom where the
    /// theme offers none, or a hue and vividness outside the limits all come back as the default or
    /// the nearest allowed value. The second is whether it had to be changed.
    pub fn normalize(&self, value: &OptionValue, dark: bool) -> (OptionValue, bool) {
        let count = self.swatch_list().len();
        match value {
            OptionValue::Num(n) if n.is_finite() && n.fract() == 0.0 && *n >= 0.0 && (*n as usize) < count => (value.clone(), false),
            OptionValue::Accent { hue, vividness } if hue.is_finite() && vividness.is_finite() => match self.custom_limits(dark) {
                Some(limits) => {
                    let clamped = limits.clamp(HueVividness { hue: *hue, vividness: *vividness });
                    let same = clamped.hue == hue.rem_euclid(360.0) && clamped.vividness == *vividness;
                    (OptionValue::Accent { hue: clamped.hue, vividness: clamped.vividness }, !same)
                }
                None => (self.default_value(dark), true),
            },
            _ => (self.default_value(dark), true),
        }
    }

    /// Whether the declaration is acceptable: bounded lists and numbers, known keys, colours that parse.
    pub fn validate(&self) -> Result<(), String> {
        let swatches = self.swatch_list();
        if swatches.len() > MAX_SWATCHES {
            return Err(format!("`swatches` has at most {MAX_SWATCHES} entries"));
        }
        for (i, swatch) in swatches.iter().enumerate() {
            let at = |m: &str| format!("`swatches[{}]` {m}", i + 1);
            match swatch {
                AccentSwatch::Plain(c) if c == "own" => {}
                AccentSwatch::Plain(c) => {
                    parse_color(c).filter(|c| c.a() == 255).ok_or_else(|| at("must be \"own\" or an opaque #rrggbb"))?;
                }
                AccentSwatch::Hue { hue, vividness } => {
                    if !(hue.is_finite() && (0.0..=360.0).contains(hue) && vividness.is_finite() && (0.0..=100.0).contains(vividness)) {
                        return Err(at("needs a hue in 0..360 and a vividness in 0..100"));
                    }
                }
                AccentSwatch::Full { colour, colors, icon_palette } => {
                    parse_color(colour).filter(|c| c.a() == 255).ok_or_else(|| at("`colour` must be an opaque #rrggbb"))?;
                    let known = keys();
                    if colors.len() > 64 || icon_palette.len() > 32 {
                        return Err(at("has too many overlay entries"));
                    }
                    for key in colors.keys() {
                        if !known.contains(&key.as_str()) {
                            return Err(at(&format!("`colors` names an unknown key {key}")));
                        }
                    }
                    for (key, value) in colors {
                        let mut probe = Tokens::dark();
                        let len = slot(&mut probe, key).map_or(0, |s| s.len());
                        crate::theme_files::colors_for_key(key, value, len).map_err(|e| at(&format!("`colors.{key}`: {e}")))?;
                    }
                    crate::theme_files::parse_icon_palette(icon_palette).map_err(|e| at(&format!("`icon_palette`: {e}")))?;
                }
            }
        }
        if let Some(AccentDefault::Swatch(i)) = &self.default
            && *i as usize >= swatches.len()
        {
            return Err("`default` must name a swatch position".into());
        }
        if matches!(&self.default, Some(AccentDefault::Named(n)) if n != "custom") {
            return Err("`default` must be a swatch position or \"custom\"".into());
        }
        if matches!(&self.default, Some(AccentDefault::Named(_))) && self.custom_setting().is_none() {
            return Err("`default` is \"custom\" but the theme offers no Custom".into());
        }
        if let Some(custom) = self.custom_setting() {
            let range = |name: &str, v: Option<[f32; 2]>, lo: f32, hi: f32| match v {
                Some([a, b]) if a.is_finite() && b.is_finite() && a >= lo && b <= hi && a <= b => Ok(()),
                Some(_) => Err(format!("`custom.{name}` must be two ascending numbers in {lo}..{hi}")),
                None => Ok(()),
            };
            range("vividness", custom.vividness, 0.0, 100.0)?;
            range("lightness", custom.lightness, 0.2, 0.95)?;
            if let Some([a, b]) = custom.hue
                && !(a.is_finite() && b.is_finite() && (0.0..=360.0).contains(&a) && (0.0..=360.0).contains(&b))
            {
                return Err("`custom.hue` must be two hues in 0..360".into());
            }
            if let Some([a, b]) = custom.lightness
                && a >= b
            {
                return Err("`custom.lightness` needs low below high".into());
            }
            if let Some(d) = custom.default
                && !(d.hue.is_finite() && d.vividness.is_finite() && (0.0..=360.0).contains(&d.hue) && (0.0..=100.0).contains(&d.vividness))
            {
                return Err("`custom.default` needs a hue in 0..360 and a vividness in 0..100".into());
            }
        }
        if let Some(names) = &self.reach
            && let Some(bad) = names.iter().find(|n| !FAMILIES.iter().any(|(f, _)| f == n))
        {
            return Err(format!("`reach` names an unknown family {bad}"));
        }
        if let Some(recipe) = &self.recipe {
            if recipe.soft.is_some_and(|s| !(0.05..=0.5).contains(&s)) {
                return Err("`recipe.soft` must be in 0.05..0.5".into());
            }
            if recipe.edge_lift.is_some_and(|s| !(0.0..=0.2).contains(&s)) {
                return Err("`recipe.edge_lift` must be in 0..0.2".into());
            }
            if recipe.on_accent.as_deref().is_some_and(|s| !matches!(s, "auto" | "dark" | "light")) {
                return Err("`recipe.on_accent` must be auto, dark or light".into());
            }
        }
        if self.pin.len() > 16 || self.pin.iter().any(|k| !FAMILY_TOKENS.contains(&k.as_str())) {
            return Err("`pin` names at most 16 tokens of the accent family".into());
        }
        if let Some(floors) = &self.floors
            && floors.text.into_iter().chain(floors.mark).any(|f| !(1.0..=21.0).contains(&f))
        {
            return Err("`floors` must be contrast ratios in 1..21".into());
        }
        Ok(())
    }
}

/// The tokens a theme may `pin`: the accent family, by key.
pub const FAMILY_TOKENS: &[&str] = &[
    "accent",
    "accent_soft",
    "selected_bg",
    "selected_ink",
    "on_accent",
    "chip",
    "form_primary",
    "form_primary_fill",
    "sel_face",
    "sel_edge",
    "body_selected",
    "manipulator",
    "joint_manipulator",
    "preview_add",
    "file_rail",
    "file_rail_hover",
    "file_rail_ink",
    "file_primary",
    "file_primary_ink",
    "file_primary_border",
];

/// The definition every theme without an `accent` entry gets, unless it opts out.
pub fn implicit_def() -> &'static OptionDef {
    static DEF: OnceLock<OptionDef> = OnceLock::new();
    DEF.get_or_init(|| OptionDef {
        id: ACCENT.into(),
        effect: None,
        kind: OptionKind::Accent(AccentSpec::default()),
        label: BTreeMap::new(),
        help: BTreeMap::new(),
        parent: None,
        advanced: false,
        section: None,
    })
}

/// What an accent choice does to a theme's tokens.
#[derive(Clone, Debug)]
pub struct Chosen {
    pub tokens: Tokens,
    /// The accent colour; `None` for the theme's own.
    pub color: Option<Color32>,
    pub reach: Reach,
    /// The swatch's icon palette overlay.
    pub icon_palette: BTreeMap<String, Value>,
}

/// The colour the accent choice shows and applies on a theme whose tokens (before the accent) are `base`.
pub fn colour_of(spec: &AccentSpec, value: &OptionValue, base: &Tokens, dark: bool) -> Option<Color32> {
    let (floor_text, floor_mark) = spec.floors();
    let _ = floor_text;
    match spec.normalize(value, dark).0 {
        OptionValue::Num(n) => match spec.swatch_list().get(n as usize)? {
            AccentSwatch::Plain(c) if c == "own" => None,
            AccentSwatch::Plain(c) => parse_color(c).map(Color32::to_opaque),
            AccentSwatch::Hue { hue, vividness } => Some(solidcraft_theme::solve_accent(
                *hue,
                *vividness,
                spec.custom_limits(dark).map_or(if dark { (0.66, 0.84) } else { (0.42, 0.60) }, |l| l.lightness),
                base.panel,
                floor_mark,
            )),
            AccentSwatch::Full { colour, .. } => parse_color(colour).map(Color32::to_opaque),
        },
        OptionValue::Accent { hue, vividness } => {
            let limits = spec.custom_limits(dark)?;
            Some(solidcraft_theme::solve_accent(hue, vividness, limits.lightness, base.panel, floor_mark))
        }
        _ => None,
    }
}

/// `base` with the accent `value` chooses: the accent family derived by the theme's recipe inside
/// its reach, then a swatch's own overlays, then pinned tokens put back. The theme's own accent
/// (and anything unreadable) is `base` unchanged.
pub fn choose(spec: &AccentSpec, value: &OptionValue, base: &Tokens, dark: bool) -> Chosen {
    let own = Chosen { tokens: *base, color: None, reach: spec.reach(), icon_palette: BTreeMap::new() };
    let Some(color) = colour_of(spec, value, base, dark) else { return own };
    let recipe = spec.recipe();
    let mut tokens = base.with_accent_recipe(color, dark, &recipe);
    let mut icon_palette = BTreeMap::new();
    if let (OptionValue::Num(n), swatches) = (spec.normalize(value, dark).0, spec.swatch_list())
        && let Some(AccentSwatch::Full { colors, icon_palette: icons, .. }) = swatches.get(n as usize)
    {
        for (key, value) in colors {
            if let Some(slot) = slot(&mut tokens, key)
                && let Ok(parsed) = crate::theme_files::colors_for_key(key, value, slot.len())
            {
                slot.copy_from_slice(&parsed);
            }
        }
        icon_palette = icons.clone();
    }
    let mut original = *base;
    for key in &spec.pin {
        if let (Some(from), Some(to)) = (slot(&mut original, key).map(|s| s.to_vec()), slot(&mut tokens, key))
            && from.len() == to.len()
        {
            to.copy_from_slice(&from);
        }
    }
    Chosen { tokens, color: Some(color), reach: spec.reach(), icon_palette }
}
