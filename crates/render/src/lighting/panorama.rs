//! The light that reaches one point of a studio from every direction, as a latitude-longitude map:
//! the surroundings and the lights, without the product, its shadow, the backdrop, the camera's
//! exposure or a display curve. Values are linear sRGB/D65 radiance in the renderer's own relative
//! scale and stay above 1 where the light does.
//!
//! The surroundings are taken over by solid angle, with their turn and intensity once. Panels and
//! the sun are sampled at the angle they are seen at, and a panel hides what is behind it, from its
//! dark side too, as the path tracers have it. A light without a size, or one smaller than a texel,
//! becomes a small even disc that lights a surface facing it as much as the light itself.

use cad_geom::lat_long::{Cover, LatLong, SeenDisc, SeenRectangle, band_shares, cone_share, hidden, seen_first, spread_points, towards, turn_shares};
use cad_values::Vec3;

use super::environment::EnvironmentResource;
use super::{MAX_HDR_WIDTH, rgbe};
use crate::job::linear_exr::ExrTask;
use crate::job::{AreaLight, CancelToken, ErrorCode, JobError, PunctualLightOptions, Result, Sun};

pub const MIN_WIDTH: u32 = 64;
/// What the renderers read back as an environment.
pub const MAX_WIDTH: u32 = MAX_HDR_WIDTH;
/// The brightest value written: what the HDR reader takes, less what the format rounds.
pub const MAX_RADIANCE: f64 = 9.9e7;
/// The smallest disc a light without a size becomes.
pub const MIN_DISC_RADIUS_RAD: f64 = std::f64::consts::PI / 360.0;
/// The most a viewpoint is from the world's origin, along each axis.
pub const MAX_ORIGIN_MM: f64 = 1e9;
/// Samples of a texel a panel or the sun only partly covers.
const SAMPLES: u32 = 256;

fn invalid(message: impl Into<String>) -> JobError {
    JobError::new(ErrorCode::InvalidRequest, message)
}
fn cancelled() -> JobError {
    JobError::new(ErrorCode::Cancelled, "the lighting map was cancelled")
}
fn vector([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

/// What is around the studio.
#[derive(Clone, Debug)]
pub enum Surroundings {
    /// The same radiance from everywhere.
    Even([f64; 3]),
    /// An HDR picture or a sky, with its own turn and intensity.
    Map(EnvironmentResource),
}

/// A light of the studio.
#[derive(Clone, Copy, Debug)]
pub enum Fixture {
    Sun(Sun),
    /// A light at infinity without a size. `incident` is what reaches a surface facing it.
    Directional {
        direction: [f64; 3],
        incident: [f64; 3],
    },
    Punctual(PunctualLightOptions),
    Area(AreaLight),
}

#[derive(Clone, Debug)]
pub struct PanoramaRequest {
    pub origin_mm: [f64; 3],
    /// Twice the height, [`MIN_WIDTH`] to [`MAX_WIDTH`] and even.
    pub width: u32,
    pub surroundings: Surroundings,
    pub fixtures: Vec<Fixture>,
}

/// How a light got into the map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placed {
    /// At the size it is seen at.
    AsSeen,
    /// As a disc of this angular radius.
    Disc {
        radius_rad: f64,
    },
    LeftOut(Reason),
}

/// Why a light sends nothing to the point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// Its intensity or colour is zero.
    Dark,
    /// The point is on the light.
    AtOrigin,
    /// The point is closer than the light's minimum distance, where the renderers leave it out too.
    TooClose,
    /// The point is outside the spot's cone.
    OutsideCone,
    /// The panel shines the other way, or is seen edge-on.
    FacesAway,
    /// Another panel stands in front of it.
    Hidden,
    /// Its disc would be brighter than the file can store.
    TooBright,
}

/// Which way the columns run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Orientation {
    /// From +X towards +Y, as SolidCraft reads an environment.
    #[default]
    Solidcraft,
    /// From +X towards -Y, as someone at the point sees them: the `OpenEXR` latitude-longitude map,
    /// whose +Y is the design's +Z, +Z its -X and +X its -Y.
    Openexr,
}

#[derive(Clone, Debug)]
pub struct Panorama {
    map: LatLong,
    origin_mm: [f64; 3],
    pixels: Vec<[f32; 3]>,
    placed: Vec<Placed>,
}

/// A panel or a light reduced to a direction, a distance and what it sends.
struct Spot {
    index: usize,
    direction: Vec3,
    distance: f64,
    incident: [f64; 3],
}

struct Panel {
    seen: SeenRectangle,
    radiance: [f64; 3],
}

impl Panorama {
    /// `stop` is asked between rows; a stopped map is an error, never half a map.
    pub fn render(request: &PanoramaRequest, stop: &dyn Fn() -> bool) -> Result<Self> {
        let width = request.width;
        if !(MIN_WIDTH..=MAX_WIDTH).contains(&width) || !width.is_multiple_of(2) {
            return Err(invalid(format!("the lighting map's width must be an even number from {MIN_WIDTH} to {MAX_WIDTH}")));
        }
        if request.origin_mm.iter().any(|v| !v.is_finite() || v.abs() > MAX_ORIGIN_MM) {
            return Err(invalid("the lighting map's origin must be finite and within 1e9 mm"));
        }
        let map = LatLong::new(width / 2).ok_or_else(|| invalid("the lighting map's size"))?;
        let mut pixels = surroundings(&request.surroundings, map, stop)?;
        let (panels, suns, spots, mut placed) = sort(request, map)?;
        cover(&mut pixels, map, &panels, &suns, stop)?;
        for spot in spots {
            let hidden = hidden(panels.iter().map(|panel| &panel.seen), spot.direction, spot.distance);
            let how = if hidden { Placed::LeftOut(Reason::Hidden) } else { disc(&mut pixels, map, &spot)? };
            if let Some(slot) = placed.get_mut(spot.index) {
                *slot = how;
            }
            if stop() {
                return Err(cancelled());
            }
        }
        if pixels.iter().flatten().any(|v| !v.is_finite() || *v < 0.0 || *v > MAX_RADIANCE) {
            return Err(invalid("the lighting is brighter than 99 million, the most an HDR file takes: lower the intensity"));
        }
        let pixels = pixels.into_iter().map(|rgb| rgb.map(|v| v as f32)).collect();
        Ok(Self { map, origin_mm: request.origin_mm, pixels, placed })
    }

    pub fn width(&self) -> u32 {
        self.map.columns()
    }
    pub fn height(&self) -> u32 {
        self.map.rows()
    }
    /// Rows from the top, each from +X towards +Y.
    pub fn pixels(&self) -> &[[f32; 3]] {
        &self.pixels
    }
    /// How each of the request's fixtures was taken over, in their order.
    pub fn placed(&self) -> &[Placed] {
        &self.placed
    }
    /// The direction a pixel of [`Self::pixels`] shows at its middle.
    pub fn direction(&self, column: u32, row: u32) -> [f64; 3] {
        let d = self.map.direction([column, row], [0.5, 0.5]);
        [d.x, d.y, d.z]
    }
    /// The brightest pixel by its largest channel: its colour and its direction.
    pub fn peak(&self) -> ([f32; 3], [f64; 3]) {
        let largest = |rgb: &[f32; 3]| rgb.iter().copied().fold(0.0_f32, f32::max);
        let mut best = (0, [0.0; 3]);
        for (at, rgb) in self.pixels.iter().enumerate() {
            if largest(rgb) > largest(&best.1) {
                best = (at, *rgb);
            }
        }
        let columns = self.width() as usize;
        (best.1, self.direction((best.0 % columns) as u32, (best.0 / columns) as u32))
    }

    /// The pixels as `orientation` has them, rows from the top.
    pub fn oriented(&self, orientation: Orientation) -> Vec<[f32; 3]> {
        match orientation {
            Orientation::Solidcraft => self.pixels.clone(),
            Orientation::Openexr => self.pixels.chunks(self.width() as usize).flat_map(|row| row.iter().rev().copied()).collect(),
        }
    }

    /// What the file says about itself, in ASCII.
    fn notes(&self, orientation: Orientation) -> Vec<String> {
        let [x, y, z] = self.origin_mm;
        let columns = match orientation {
            Orientation::Solidcraft => "Top row +Z; the seam and first column at +X; columns run towards +Y (SolidCraft environment)",
            Orientation::Openexr => {
                "Top row +Z; the seam and first column at +X; columns run towards -Y (OpenEXR lat-long: +Y up is +Z, +Z is -X, +X is -Y)"
            }
        };
        vec![
            "SolidCraft studio lighting at one point, without the product".into(),
            format!("Origin in the design (mm): {x} {y} {z}"),
            columns.into(),
            "Linear sRGB/D65 relative radiance; no exposure, tone mapping or clipping; scale 1".into(),
        ]
    }

    /// A Radiance .hdr file. Each pixel's channels share an exponent: a channel is off by at most
    /// 1/256 of the pixel's largest one.
    pub fn hdr(&self, orientation: Orientation, stop: &dyn Fn() -> bool) -> Result<Vec<u8>> {
        rgbe::encode(self.width(), self.height(), &self.oriented(orientation), &self.notes(orientation), stop)
            .map_err(|e| if e.code == super::HdrErrorCode::Cancelled { cancelled() } else { JobError::new(ErrorCode::EncodingFailed, e.message) })
    }

    /// An uncompressed `OpenEXR` file of 32-bit floats: every value exactly.
    pub fn exr(&self, orientation: Orientation, stop: &dyn Fn() -> bool) -> Result<Vec<u8>> {
        let pixels = self.oriented(orientation).into_iter().map(|[r, g, b]| [r, g, b, 1.0]).collect();
        let notes = self.notes(orientation).join("\n");
        let mut task =
            ExrTask::new_panorama(self.width(), self.height(), pixels, CancelToken::default(), &notes, orientation == Orientation::Openexr)?;
        while !task.step(16)? {
            if stop() {
                return Err(cancelled());
            }
        }
        Ok(task.finish()?.0)
    }
}

/// The surroundings alone, each texel the mean over its solid angle.
fn surroundings(from: &Surroundings, map: LatLong, stop: &dyn Fn() -> bool) -> Result<Vec<[f64; 3]>> {
    let (columns, rows) = (map.columns(), map.rows());
    let count = columns as usize * rows as usize;
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(count).map_err(|_| JobError::new(ErrorCode::AllocationFailed, "lighting map allocation failed"))?;
    let source = match from {
        Surroundings::Even(radiance) => {
            pixels.resize(count, *radiance);
            return Ok(pixels);
        }
        Surroundings::Map(source) => source,
    };
    let prepared = source.prepare(&CancelToken::default())?;
    let (turn, intensity) = (source.info().rotation_rad, source.info().intensity);
    let [from_columns, from_rows] = prepared.dimensions();
    let across: Vec<Vec<(u32, f64)>> = (0..columns).map(|column| turn_shares(column, columns, from_columns, turn)).collect();
    for row in 0..rows {
        if stop() {
            return Err(cancelled());
        }
        // The source's rows first, then its columns: the shares of a texel are their products.
        let mut band = vec![[0.0_f64; 3]; from_columns as usize];
        for (index, share) in band_shares(row, rows, from_rows) {
            let texels = prepared.texels().iter().skip(index as usize * from_columns as usize);
            for (sum, texel) in band.iter_mut().zip(texels) {
                add(sum, texel.rgb.map(f64::from), share * intensity);
            }
        }
        pixels.extend(across.iter().map(|shares| {
            let mut sum = [0.0; 3];
            for (index, share) in shares {
                add(&mut sum, band.get(*index as usize).copied().unwrap_or_default(), *share);
            }
            sum
        }));
    }
    Ok(pixels)
}

fn add(sum: &mut [f64; 3], rgb: [f64; 3], share: f64) {
    for (sum, value) in sum.iter_mut().zip(rgb) {
        *sum += value * share;
    }
}

type Sorted = (Vec<Panel>, Vec<(SeenDisc, [f64; 3])>, Vec<Spot>, Vec<Placed>);

/// What each light is from the origin: a panel, a sun, or a spot of light.
fn sort(request: &PanoramaRequest, map: LatLong) -> Result<Sorted> {
    let origin = vector(request.origin_mm);
    // A texel at the equator: what is smaller is better told by its energy than by its outline.
    let texel = map.solid_angle(map.rows() / 2);
    let (mut panels, mut suns, mut spots) = (Vec::new(), Vec::new(), Vec::new());
    let mut placed = Vec::with_capacity(request.fixtures.len());
    for (index, fixture) in request.fixtures.iter().enumerate() {
        let dark = |rgb: [f64; 3]| rgb.into_iter().all(|v| v <= 0.0);
        placed.push(match *fixture {
            Fixture::Sun(sun) => {
                sun.validate()?;
                let seen = SeenDisc::new(vector(sun.direction), sun.angular_radius_rad).ok_or_else(|| invalid("the sun's direction"))?;
                if dark(sun.radiance) {
                    Placed::LeftOut(Reason::Dark)
                } else if seen.solid_angle() < texel {
                    // The disc's light on a surface facing it: π sin² of its angular radius.
                    let facing = std::f64::consts::PI * sun.angular_radius_rad.sin().powi(2);
                    spots.push(Spot { index, direction: seen.axis(), distance: f64::INFINITY, incident: sun.radiance.map(|v| v * facing) });
                    Placed::AsSeen
                } else {
                    suns.push((seen, sun.radiance));
                    Placed::AsSeen
                }
            }
            Fixture::Directional { direction, incident } => {
                let (direction, _) = towards(Vec3::ZERO, vector(direction)).ok_or_else(|| invalid("a directional light needs a direction"))?;
                if dark(incident) {
                    Placed::LeftOut(Reason::Dark)
                } else {
                    spots.push(Spot { index, direction, distance: f64::INFINITY, incident });
                    Placed::AsSeen
                }
            }
            Fixture::Punctual(light) => match punctual(&light, origin)? {
                Ok((direction, distance, incident)) => {
                    spots.push(Spot { index, direction, distance, incident });
                    Placed::AsSeen
                }
                Err(reason) => Placed::LeftOut(reason),
            },
            Fixture::Area(light) => {
                light.validate()?;
                let centre = vector(light.center) - origin;
                let seen = SeenRectangle::new(centre, vector(light.u), vector(light.v)).ok_or_else(|| invalid("an area light needs two sides"))?;
                let size = seen.solid_angle();
                let shines = seen.faces_viewpoint() && !dark(light.radiance);
                if seen.holds_viewpoint() {
                    Placed::LeftOut(Reason::AtOrigin)
                } else {
                    let small = size < texel;
                    if small && let Some((direction, distance)) = towards(Vec3::ZERO, centre).filter(|_| shines && size > 0.0) {
                        spots.push(Spot { index, direction, distance, incident: light.radiance.map(|v| v * size) });
                    } else if !small {
                        panels.push(Panel { seen, radiance: if shines { light.radiance } else { [0.0; 3] } });
                    }
                    match (dark(light.radiance), shines && size > 0.0) {
                        (true, _) => Placed::LeftOut(Reason::Dark),
                        (false, false) => Placed::LeftOut(Reason::FacesAway),
                        (false, true) => Placed::AsSeen,
                    }
                }
            }
        });
    }
    Ok((panels, suns, spots, placed))
}

/// A point or spot light's direction, distance and light on a surface facing it at `origin`, as the
/// ray tracers have it.
fn punctual(light: &PunctualLightOptions, origin: Vec3) -> Result<std::result::Result<(Vec3, f64, [f64; 3]), Reason>> {
    light.validate()?;
    let Some((direction, distance)) = towards(origin, vector(light.position_mm)) else { return Ok(Err(Reason::AtOrigin)) };
    if distance < light.minimum_distance_mm {
        return Ok(Err(Reason::TooClose));
    }
    if light.intensity <= 0.0 || light.color.iter().all(|v| *v <= 0.0) {
        return Ok(Err(Reason::Dark));
    }
    let cone = match light.cone {
        None => 1.0,
        Some(cone) => {
            let (axis, _) = towards(Vec3::ZERO, vector(cone.emitted_axis)).ok_or_else(|| invalid("a spot light needs an axis"))?;
            cone_share(axis, -direction, cone.inner_half_angle_radians.cos(), cone.outer_half_angle_radians.cos())
        }
    };
    if cone <= 0.0 {
        return Ok(Err(Reason::OutsideCone));
    }
    let falloff = light.reference_distance_mm / distance;
    Ok(Ok((direction, distance, light.color.map(|v| v * light.intensity * falloff * falloff * cone))))
}

/// Lays the panels and suns over the surroundings. A texel one of them covers in part takes the mean
/// of [`SAMPLES`] directions spread over its solid angle.
fn cover(pixels: &mut [[f64; 3]], map: LatLong, panels: &[Panel], suns: &[(SeenDisc, [f64; 3])], stop: &dyn Fn() -> bool) -> Result<()> {
    if panels.is_empty() && suns.is_empty() {
        return Ok(());
    }
    let points: Vec<[f64; 2]> = spread_points(SAMPLES).collect();
    for (row, texels) in (0..map.rows()).zip(pixels.chunks_mut(map.columns() as usize)) {
        if stop() {
            return Err(cancelled());
        }
        for (column, texel) in (0..map.columns()).zip(texels) {
            let middle = map.direction([column, row], [0.5, 0.5]);
            let covers =
                panels.iter().map(|panel| panel.seen.cover(middle, map.reach())).chain(suns.iter().map(|(sun, _)| sun.cover(middle, map.reach())));
            let (mut met, mut part) = (false, false);
            for cover in covers {
                met |= cover != Cover::None;
                part |= cover == Cover::Part;
            }
            if !met {
                continue;
            }
            let around = *texel;
            // The nearest panel, or the suns over the surroundings.
            let along = |direction: Vec3| {
                let nearest = seen_first(panels.iter().map(|panel| &panel.seen), direction).and_then(|place| panels.get(place));
                nearest.map_or_else(
                    || {
                        let mut sum = around;
                        for (_, radiance) in suns.iter().filter(|(sun, _)| sun.holds(direction)) {
                            add(&mut sum, *radiance, 1.0);
                        }
                        sum
                    },
                    |panel| panel.radiance,
                )
            };
            *texel = if part {
                let mut sum = [0.0; 3];
                for point in &points {
                    add(&mut sum, along(map.direction([column, row], *point)), 1.0);
                }
                sum.map(|v| v / f64::from(SAMPLES))
            } else {
                along(middle)
            };
        }
    }
    Ok(())
}

/// Adds a light without a size as an even disc, scaled so that the map's texels light a surface
/// facing it with exactly `spot.incident`.
fn disc(pixels: &mut [[f64; 3]], map: LatLong, spot: &Spot) -> Result<Placed> {
    let radius = MIN_DISC_RADIUS_RAD.max(1.5 * map.step());
    let seen = SeenDisc::new(spot.direction, radius).ok_or_else(|| invalid("a light's direction"))?;
    let points: Vec<[f64; 2]> = spread_points(SAMPLES).collect();
    let mut covered = Vec::new();
    let mut facing = 0.0;
    for row in seen.rows(map) {
        for column in 0..map.columns() {
            let middle = map.direction([column, row], [0.5, 0.5]);
            let share = match seen.cover(middle, map.reach()) {
                Cover::None => continue,
                Cover::All => 1.0,
                Cover::Part => points.iter().filter(|point| seen.holds(map.direction([column, row], **point))).count() as f64 / f64::from(SAMPLES),
            };
            if share > 0.0 {
                facing += share * map.solid_angle(row) * seen.cosine(middle);
                covered.push((row as usize * map.columns() as usize + column as usize, share));
            }
        }
    }
    if facing <= 0.0 {
        return Err(invalid("a light's disc is outside the map"));
    }
    let radiance = spot.incident.map(|v| v / facing);
    if radiance.iter().any(|v| !v.is_finite() || *v > MAX_RADIANCE) {
        return Ok(Placed::LeftOut(Reason::TooBright));
    }
    for (at, share) in covered {
        if let Some(texel) = pixels.get_mut(at) {
            add(texel, radiance, share);
        }
    }
    Ok(Placed::Disc { radius_rad: radius })
}

#[cfg(test)]
#[path = "panorama_tests.rs"]
mod tests;
