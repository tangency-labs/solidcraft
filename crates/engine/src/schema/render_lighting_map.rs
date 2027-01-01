//! Contract and reply of `render.environment.export` in `cmd/render/lighting_map.rs`: a shot's
//! lighting as one 360° map. The handler reads this same parameter type and refuses unknown keys.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::render_lights::Visibility;

fn width() -> u32 {
    1024
}

/// What the map holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Include {
    /// The environment alone: an even light, a sky or an HDR picture.
    Environment,
    /// The environment and the lights.
    #[default]
    EnvironmentAndLights,
}

/// Which way the map's columns run from the seam at +X. The top row is +Z either way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MapOrientation {
    /// Towards +Y, as SolidCraft reads an environment.
    #[default]
    Solidcraft,
    /// Towards -Y, as someone at the origin sees them: the OpenEXR latitude-longitude map, which
    /// other programs expect.
    Openexr,
}

/// Write the light that reaches one point of a shot from every direction as a 2:1
/// latitude-longitude map: Radiance (.hdr) or OpenEXR (.exr) by the path's extension. The map holds
/// the environment and the lights, never the product, its shadow, the stage, the background
/// picture, the exposure or a display curve, and values above 1 stay. The design doesn't change and
/// nothing is rendered. A light without a size becomes a small disc that gives a surface facing it
/// the same light. One map holds the light at one point: further from it, nearby lights would come
/// from elsewhere and have another strength.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LightingMapParams {
    /// Where to write the map, ending in `.hdr` or `.exr`: 1 to 4096 bytes, without control
    /// characters. A failed or cancelled export leaves a file already there as it was.
    pub path: String,
    /// Replace a file already at `path`. Default: false, which refuses.
    #[serde(default)]
    pub overwrite: bool,
    /// The saved render setup to take the lighting from. Not together with `settings`.
    pub setup: Option<String>,
    /// A complete render setup, as `render.settings.get` gives one; it is not saved. With neither,
    /// the default setup.
    #[schemars(with = "Option<std::collections::BTreeMap<String, Value>>")]
    pub settings: Option<Value>,
    /// The map's width in pixels, twice its height: an even number from 64 to 2048. Default: 1024.
    #[serde(default = "width")]
    #[schemars(range(min = 64, max = 2048))]
    pub width: u32,
    /// The point the light is taken at (mm). Default: the middle of the visible product, or the
    /// setup's camera target when nothing is visible.
    pub origin_mm: Option<[f64; 3]>,
    /// Default: `environment_and_lights`.
    #[serde(default)]
    pub include: Include,
    /// Only these lights, by their id in `render.lights.list`. Default: all of them.
    pub lights: Option<Vec<String>>,
    /// Lights to leave out, as in the Render workspace: `muted` ids, or all but `solo`.
    #[serde(default)]
    pub visibility: Visibility,
    /// Default: `solidcraft`.
    #[serde(default)]
    pub orientation: MapOrientation,
}

/// Where the origin came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OriginFrom {
    Given,
    ProductCenter,
    CameraTarget,
}

/// The environment as the setup has it. Its turn and intensity are already in the map: use the map
/// with no turn and an intensity of 1.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MapEnvironment {
    /// The setup has no environment: dark but for the lights.
    None,
    Even {
        radiance: [f64; 3],
    },
    Sky {
        rotation_rad: f64,
        intensity: f64,
    },
    Hdr {
        sha256: String,
        rotation_rad: f64,
        intensity: f64,
    },
}

/// How a light got into the map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LightShown {
    /// At the size it is seen at.
    AsSeen,
    /// As an even disc of `disc_radius_deg` that gives a surface facing it the same light.
    Disc,
    /// Not in the map, for `reason`.
    LeftOut,
}

/// Why a light is not in the map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LeftOutReason {
    /// Only the environment was asked for.
    EnvironmentOnly,
    /// It is not in `lights`.
    NotChosen,
    /// Muted, or another light is solo.
    Muted,
    /// Its intensity is zero.
    Dark,
    /// The origin is on the light.
    AtOrigin,
    /// The origin is within the light's minimum distance, where a render leaves it out too.
    TooClose,
    /// The origin is outside the spot's cone.
    OutsideCone,
    /// The panel shines away from the origin. It still hides what is behind it.
    FacesAway,
    /// Another panel is in front of it.
    Hidden,
    /// Its disc would be brighter than the file can store.
    TooBright,
}

#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct MapLight {
    /// As `render.lights.list` gives it.
    pub id: String,
    pub name: String,
    pub shown: LightShown,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disc_radius_deg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<LeftOutReason>,
}

/// What a setup has that changes the light in a render and that no map holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NotInMap {
    /// The atmosphere's absorption and scattering.
    Atmosphere,
    /// The ground or backdrop panels and the light they reflect.
    Stage,
}

/// What a map holds, before it is written.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct LightingMapInfo {
    pub width: u32,
    pub height: u32,
    /// The point the light was taken at (mm).
    pub origin_mm: [f64; 3],
    pub origin_from: OriginFrom,
    pub include: Include,
    pub environment: MapEnvironment,
    pub lights: Vec<MapLight>,
    /// What else of the setup the map leaves out.
    pub not_in_map: Vec<NotInMap>,
    /// The brightest pixel, before the file format rounds it.
    pub peak_radiance: [f32; 3],
    /// The direction from the origin to it, in the design.
    pub peak_direction: [f64; 3],
}

/// What `render.environment.export` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LightingMapExported {
    pub path: String,
    /// `hdr` or `exr`.
    pub format: &'static str,
    pub bytes: usize,
    #[serde(flatten)]
    pub map: LightingMapInfo,
    pub orientation: MapOrientation,
    /// The top row's direction in the design, `+Z`.
    pub up: &'static str,
    /// The direction of the seam, where the first column starts, `+X`.
    pub seam: &'static str,
    /// The direction a quarter of the width on from the seam.
    pub columns_towards: &'static str,
    /// Always `linear_srgb_d65`.
    pub color_space: &'static str,
    /// What a stored value is multiplied by to get the setup's relative radiance: always 1.
    pub scale: f64,
    /// The most a channel is off in the file, as a part of its pixel's largest channel.
    pub rounding: f64,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
