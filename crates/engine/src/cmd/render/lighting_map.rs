//! `render.environment.export`: a shot's environment and lights as a 360° map at one point. The map
//! itself is `solidcraft_render::lighting::panorama`'s; here a setup becomes its request and a file.

use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::render_settings::{RenderJob, RenderSettings, RenderSetup, SkyEnvironment};
use solidcraft_render::job::{AreaLight, ErrorCode, JobError, PunctualLightOptions, SpotConeOptions, Sun};
use solidcraft_render::lighting::environment::EnvironmentSource;
use solidcraft_render::lighting::panorama::{Fixture, Orientation, Panorama, PanoramaRequest, Placed, Reason, Surroundings};

use crate::params::bad;
use crate::schema::render_lighting_map::{
    Include, LeftOutReason, LightShown, LightingMapExported, LightingMapInfo, LightingMapParams, MapEnvironment, MapLight, MapOrientation, NotInMap,
    OriginFrom,
};
use crate::schema::render_lights::{Geometry, Light, Visibility};
use crate::{EngineError, Result, Session};

const COMMAND: &str = "render.environment.export";

/// The lighting of a setup, taken from the design: what a map is made of, whatever its size.
#[derive(Clone)]
pub struct Lighting {
    surroundings: Surroundings,
    /// The lights that are in, by their place in `lights`.
    fixtures: Vec<(usize, Fixture)>,
    info: LightingMapInfo,
}

/// A finished map and what it holds.
pub struct LightingMap {
    pub panorama: Panorama,
    pub info: LightingMapInfo,
}

impl Lighting {
    /// Reads the design only; the origin defaults to the middle of the visible product.
    pub fn of(
        s: &Session,
        setup: &RenderSetup,
        include: Include,
        chosen: Option<&[String]>,
        visibility: &Visibility,
        origin_mm: Option<[f64; 3]>,
    ) -> Result<Self> {
        let refuse = |e: String| bad(COMMAND, e);
        setup.validate().map_err(|e| refuse(e.to_string()))?;
        let all = crate::render_lights::inspect(setup).map_err(refuse)?;
        for id in chosen.into_iter().flatten().chain(&visibility.solo).chain(&visibility.muted) {
            if !all.iter().any(|light| light.id == *id) {
                return Err(bad(COMMAND, format!("the setup has no light `{id}`: see render.lights.list")));
            }
        }
        let (origin_mm, origin_from) = match origin_mm {
            Some(origin) => (origin, OriginFrom::Given),
            None => match crate::view::product_bounds(s)? {
                bounds if bounds.is_empty() => (<[f64; 3]>::from(setup.camera.target), OriginFrom::CameraTarget),
                bounds => (<[f64; 3]>::from(bounds.center()), OriginFrom::ProductCenter),
            },
        };
        let (surroundings, environment) = surroundings(s, setup)?;
        let mut fixtures = Vec::new();
        let mut lights = Vec::with_capacity(all.len());
        for (index, light) in all.iter().enumerate() {
            let reason = if include == Include::Environment {
                Some(LeftOutReason::EnvironmentOnly)
            } else if chosen.is_some_and(|ids| !ids.contains(&light.id)) {
                Some(LeftOutReason::NotChosen)
            } else if !visibility.visible(&light.id) {
                Some(LeftOutReason::Muted)
            } else {
                fixtures.push((index, fixture(light)));
                None
            };
            let shown = if reason.is_some() { LightShown::LeftOut } else { LightShown::AsSeen };
            lights.push(MapLight { id: light.id.clone(), name: light.name.clone(), shown, disc_radius_deg: None, reason });
        }
        let volume = match &setup.job {
            Some(RenderJob::CpuRaytrace { options, .. }) => options.volume.is_some(),
            Some(RenderJob::GpuPath { options, .. }) => options.volume.is_some(),
            Some(RenderJob::Raster { .. }) | None => false,
        };
        let not_in_map = [(volume, NotInMap::Atmosphere), (!setup.stage.is_empty(), NotInMap::Stage)];
        let info = LightingMapInfo {
            width: 0,
            height: 0,
            origin_mm,
            origin_from,
            include,
            environment,
            lights,
            not_in_map: not_in_map.into_iter().filter_map(|(has, what)| has.then_some(what)).collect(),
            peak_radiance: [0.0; 3],
            peak_direction: [0.0, 0.0, 1.0],
        };
        Ok(Self { surroundings, fixtures, info })
    }

    /// The map, `width` pixels wide. Needs no session, so it can run beside the window; `stop` is
    /// asked between rows.
    pub fn map(&self, width: u32, stop: &dyn Fn() -> bool) -> Result<LightingMap> {
        let request = PanoramaRequest {
            origin_mm: self.info.origin_mm,
            width,
            surroundings: self.surroundings.clone(),
            fixtures: self.fixtures.iter().map(|(_, fixture)| *fixture).collect(),
        };
        let panorama = Panorama::render(&request, stop).map_err(failed)?;
        let mut info = self.info.clone();
        (info.width, info.height) = (panorama.width(), panorama.height());
        (info.peak_radiance, info.peak_direction) = panorama.peak();
        for ((index, _), placed) in self.fixtures.iter().zip(panorama.placed()) {
            let Some(light) = info.lights.get_mut(*index) else { continue };
            match placed {
                Placed::AsSeen => light.shown = LightShown::AsSeen,
                Placed::Disc { radius_rad } => {
                    light.shown = LightShown::Disc;
                    light.disc_radius_deg = Some(radius_rad.to_degrees());
                }
                Placed::LeftOut(reason) => {
                    light.shown = LightShown::LeftOut;
                    light.reason = Some(match reason {
                        Reason::Dark => LeftOutReason::Dark,
                        Reason::AtOrigin => LeftOutReason::AtOrigin,
                        Reason::TooClose => LeftOutReason::TooClose,
                        Reason::OutsideCone => LeftOutReason::OutsideCone,
                        Reason::FacesAway => LeftOutReason::FacesAway,
                        Reason::Hidden => LeftOutReason::Hidden,
                        Reason::TooBright => LeftOutReason::TooBright,
                    });
                }
            }
        }
        Ok(LightingMap { panorama, info })
    }
}

fn failed(e: JobError) -> EngineError {
    if e.code == ErrorCode::Cancelled { EngineError::Cancelled(COMMAND.into()) } else { bad(COMMAND, e.to_string()) }
}

/// A light of the list as the map takes it. Its colour times its intensity is a panel's or the sun's
/// radiance, and what any other light sends a surface facing it.
fn fixture(light: &Light) -> Fixture {
    let sent = light.colour.map(|c| c * light.intensity);
    let punctual = |position_mm, reference_distance_mm, minimum_distance_mm, cone| {
        Fixture::Punctual(PunctualLightOptions {
            position_mm,
            color: light.colour,
            intensity: light.intensity,
            reference_distance_mm,
            minimum_distance_mm,
            cone,
        })
    };
    match light.geometry {
        Geometry::Directional { direction, angular_radius_rad: None } => Fixture::Directional { direction, incident: sent },
        Geometry::Directional { direction, angular_radius_rad: Some(angular_radius_rad) } => {
            Fixture::Sun(Sun { direction, angular_radius_rad, radiance: sent })
        }
        Geometry::Point { position_mm, reference_distance_mm, minimum_distance_mm } => {
            punctual(position_mm, reference_distance_mm, minimum_distance_mm, None)
        }
        Geometry::Spot {
            position_mm,
            reference_distance_mm,
            minimum_distance_mm,
            emitted_axis,
            inner_half_angle_radians,
            outer_half_angle_radians,
        } => punctual(
            position_mm,
            reference_distance_mm,
            minimum_distance_mm,
            Some(SpotConeOptions { emitted_axis, inner_half_angle_radians, outer_half_angle_radians }),
        ),
        Geometry::Area { position_mm, edge_u_mm, edge_v_mm } => {
            Fixture::Area(AreaLight { center: position_mm, u: edge_u_mm.map(|v| v * 0.5), v: edge_v_mm.map(|v| v * 0.5), radiance: sent })
        }
    }
}

/// The setup's environment with its own turn and intensity, which the map applies, and only there.
fn surroundings(s: &Session, setup: &RenderSetup) -> Result<(Surroundings, MapEnvironment)> {
    let refuse = |e: String| bad(COMMAND, e);
    let even = |radiance: [f64; 3]| {
        let kind = if radiance == [0.0; 3] { MapEnvironment::None } else { MapEnvironment::Even { radiance } };
        (Surroundings::Even(radiance), kind)
    };
    let (sky, hdr, constant) = match &setup.job {
        Some(RenderJob::CpuRaytrace { options, .. }) => (
            options.sky.as_ref(),
            options.hdr.as_ref().map(|hdr| (hdr.resource, hdr.rotation_rad, hdr.intensity, false)),
            options.environment.map_or([0.0; 3], |e| e.color.map(|c| c * e.intensity)),
        ),
        Some(RenderJob::GpuPath { options, .. }) => (
            options.environment.as_ref(),
            options.hdr.as_ref().map(|hdr| (hdr.resource, hdr.rotation_rad, hdr.intensity, hdr.assume_linear_srgb)),
            options.lighting.map_or([0.0; 3], |lighting| lighting.environment),
        ),
        Some(RenderJob::Raster { .. }) | None => (None, None, [0.0; 3]),
    };
    if let Some((id, rotation_rad, intensity, assume_linear)) = hdr {
        let resource = s.doc.render.resources.required(&id).map_err(|e| refuse(e.to_string()))?;
        let source = EnvironmentSource::from_hdr(resource.source(), rotation_rad, intensity, assume_linear).map_err(|e| refuse(e.to_string()))?;
        return Ok((Surroundings::Map(Arc::new(source)), MapEnvironment::Hdr { sha256: id.to_string(), rotation_rad, intensity }));
    }
    if let Some(SkyEnvironment::Sky { gradient, rotation_rad, intensity }) = sky {
        let source = EnvironmentSource::sky(*gradient, *rotation_rad, *intensity).map_err(|e| refuse(e.to_string()))?;
        return Ok((Surroundings::Map(Arc::new(source)), MapEnvironment::Sky { rotation_rad: *rotation_rad, intensity: *intensity }));
    }
    Ok(even(constant))
}

pub(super) fn export(s: &mut Session, params: &Value) -> Result<Value> {
    let input: LightingMapParams = serde_json::from_value(params.clone()).map_err(|e| bad(COMMAND, e.to_string()))?;
    let path = std::path::Path::new(&input.path);
    let ends = |with: &str| path.extension().is_some_and(|x| x.eq_ignore_ascii_case(with));
    let hdr = ends("hdr");
    if input.path.len() > 4096 || input.path.chars().any(char::is_control) || !(hdr || ends("exr")) {
        return Err(bad(COMMAND, "a bounded destination ending in .hdr or .exr is required"));
    }
    // The writers below are the app's own too and don't check a request's folders.
    solidcraft_io::vfs::check(&input.path).map_err(|e| bad(COMMAND, e.to_string()))?;
    let setup = match (&input.setup, input.settings) {
        (Some(_), Some(_)) => return Err(bad(COMMAND, "choose setup or settings, not both")),
        (Some(name), None) => {
            RenderSettings::validate_name(name).map_err(|e| bad(COMMAND, e.to_string()))?;
            s.doc.render.setups.get(name).cloned().ok_or_else(|| bad(COMMAND, format!("there is no render setup named `{name}`")))?
        }
        (None, Some(settings)) => serde_json::from_value::<RenderSetup>(settings).map_err(|e| bad(COMMAND, e.to_string()))?,
        (None, None) => RenderSetup::default(),
    };
    let stop = solidcraft_doc::progress::cancelled;
    let lighting = Lighting::of(s, &setup, input.include, input.lights.as_deref(), &input.visibility, input.origin_mm)?;
    let map = lighting.map(input.width, &stop)?;
    let (orientation, columns_towards) = match input.orientation {
        MapOrientation::Solidcraft => (Orientation::Solidcraft, "+Y"),
        MapOrientation::Openexr => (Orientation::Openexr, "-Y"),
    };
    let bytes = if hdr { map.panorama.hdr(orientation, &stop) } else { map.panorama.exr(orientation, &stop) }.map_err(failed)?;
    if stop() {
        return Err(EngineError::Cancelled(COMMAND.into()));
    }
    let reply = LightingMapExported {
        format: if hdr { "hdr" } else { "exr" },
        bytes: bytes.len(),
        map: map.info,
        orientation: input.orientation,
        up: "+Z",
        seam: "+X",
        columns_towards,
        color_space: "linear_srgb_d65",
        scale: 1.0,
        rounding: if hdr { 1.0 / 256.0 } else { 0.0 },
        path: input.path.clone(),
        param_warnings: Vec::new(),
    };
    // Typed before the write: a reply that fails then leaves no file behind.
    let reply = super::typed_reply(COMMAND, reply)?;
    let written =
        if input.overwrite { solidcraft_io::write_atomic(path, &bytes, false) } else { solidcraft_io::safe_write::create_atomic(path, &bytes) };
    written.map_err(|e| bad(COMMAND, format!("could not write the lighting map: {e}")))?;
    Ok(reply)
}
