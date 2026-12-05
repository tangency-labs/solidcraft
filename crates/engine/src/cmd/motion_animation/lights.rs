//! Sample a finite render rig on the same integer grid as CAD poses and camera keys.
use serde::Deserialize;
use serde_json::Value;
use solidcraft_render::job::{
    AreaLight, AreaLights, MAX_AREA_LIGHTS, MAX_PUNCTUAL_LIGHTS, PunctualLights,
};

use super::{CameraEasing, validate_pose_range};
use crate::{Result, Session, params::bad};

const CMD: &str = "animation lights";
const MAX_KEYS_PER_TRACK: usize = 256;

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Key {
    at: f64,
    #[serde(default)]
    easing: CameraEasing,
    #[serde(default)]
    position_mm: Option<[f64; 3]>,
    #[serde(default)]
    output: Option<[f64; 3]>,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Punctual,
    Area,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Track {
    kind: Kind,
    slot: usize,
    keys: Vec<Key>,
}

#[derive(Clone, Copy)]
struct State {
    position: [f64; 3],
    output: [f64; 3],
}

fn sample(keys: &[(Key, State)], u: f64) -> State {
    let right = keys.partition_point(|(key, _)| key.at < u);
    let Some(&(to, end)) = keys.get(right) else {
        return keys[keys.len() - 1].1;
    };
    if right == 0 || to.at == u {
        return end;
    }
    let (from, start) = keys[right - 1];
    let t = from.easing.apply((u - from.at) / (to.at - from.at));
    let lerp = |a: [f64; 3], b: [f64; 3]| {
        std::array::from_fn(|i| ((1.0 - t) * a[i] + t * b[i]).clamp(a[i].min(b[i]), a[i].max(b[i])))
    };
    State {
        position: lerp(start.position, end.position),
        output: lerp(start.output, end.output),
    }
}

impl Session {
    /// Evaluate camera-independent point/spot and rectangle light motion on a detached, immutable rig.
    ///
    /// Tracks target slots in the provided light arrays; callers must bind tracks to the same
    /// frozen rig revision, not reuse slots across insertions/deletions or reordered rigs.
    /// Keys optionally replace world position and scene-linear RGB output. A missing field uses
    /// the base field, as with camera keys. Spots keep their authored cone; rectangles retain
    /// their orientation and size. Light insertion, rotation and environment animation are not
    /// supported by this evaluator. The method neither saves nor renders any frame.
    pub fn sample_animation_lights(
        punctual: PunctualLights,
        areas: AreaLights,
        tracks: &Value,
        frames: usize,
        output: std::ops::Range<usize>,
    ) -> Result<Vec<(PunctualLights, AreaLights)>> {
        validate_pose_range(CMD, frames, &output)?;
        let tracks = tracks
            .as_array()
            .filter(|v| v.len() <= MAX_PUNCTUAL_LIGHTS + MAX_AREA_LIGHTS)
            .ok_or_else(|| bad(CMD, "expected a bounded array of light tracks"))?;
        let base_punctual: Vec<_> = punctual.iter().copied().collect();
        let base_areas: Vec<_> = areas.iter().copied().collect();
        let mut resolved = Vec::with_capacity(tracks.len());
        for track in tracks {
            if !track
                .get("keys")
                .and_then(Value::as_array)
                .is_some_and(|keys| (1..=MAX_KEYS_PER_TRACK).contains(&keys.len()))
            {
                return Err(bad(CMD, "provide 1…256 keys per light track"));
            }
            let Track { kind, slot, keys } =
                serde_json::from_value(track.clone()).map_err(|why| bad(CMD, why.to_string()))?;
            if resolved.iter().any(|(k, s, _)| (*k, *s) == (kind, slot)) {
                return Err(bad(CMD, "duplicate light track target"));
            }
            let (base, upper) = match kind {
                Kind::Punctual => base_punctual.get(slot).map(|p| {
                    (
                        State {
                            position: p.position_mm,
                            output: p.color.map(|c| c * p.intensity),
                        },
                        64.0,
                    )
                }),
                Kind::Area => base_areas.get(slot).map(|a| {
                    (
                        State {
                            position: a.center,
                            output: a.radiance,
                        },
                        1e6,
                    )
                }),
            }
            .ok_or_else(|| bad(CMD, "light slot is absent from the frozen rig"))?;
            let mut last = -1.0;
            let states = keys.into_iter().map(|key| {
                let position = key.position_mm.unwrap_or(base.position);
                let output = key.output.unwrap_or(base.output);
                if !(0.0..=1.0).contains(&key.at) || key.at <= last
                    || !position.iter().all(|v| v.is_finite() && v.abs() <= 1e9)
                    || !output.iter().all(|v| (0.0..=upper).contains(v))
                {
                    return Err(bad(CMD, "keys require increasing finite times in 0..1, bounded position and nonnegative bounded RGB output"));
                }
                last = key.at;
                Ok((key, State { position, output }))
            }).collect::<Result<Vec<_>>>()?;
            resolved.push((kind, slot, states));
        }
        output
            .map(|index| {
                let mut points = base_punctual.clone();
                let mut rectangles = base_areas.clone();
                let u = index as f64 / (frames - 1) as f64;
                for (kind, slot, keys) in &resolved {
                    let state = sample(keys, u);
                    match kind {
                        Kind::Punctual => {
                            let p = &mut points[*slot];
                            p.position_mm = state.position;
                            if state.output == p.color.map(|c| c * p.intensity) {
                                continue;
                            }
                            let intensity = state.output.into_iter().fold(0.0_f64, f64::max);
                            p.intensity = intensity;
                            p.color = if intensity > 0.0 {
                                state.output.map(|c| c / intensity)
                            } else {
                                p.color
                            };
                        }
                        Kind::Area => {
                            let a: &mut AreaLight = &mut rectangles[*slot];
                            a.center = state.position;
                            a.radiance = state.output;
                        }
                    }
                }
                Ok((
                    PunctualLights::new(&points).map_err(|why| bad(CMD, why.to_string()))?,
                    AreaLights::new(&rectangles).map_err(|why| bad(CMD, why.to_string()))?,
                ))
            })
            .collect()
    }
}
