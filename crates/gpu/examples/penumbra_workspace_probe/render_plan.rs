//! Candidate workspace policy. Pure negotiation; never submits or silently
//! weakens a job. Numeric presets are experimental, not released defaults.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Quality {
    Preview,
    Studio,
    Final,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Effect {
    Glass,
    RoughGlass,
    Dispersion,
    Caustics,
    Adaptive,
    Denoise,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Producer {
    Penumbra,
    QualifiedCpu,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Features(pub u8);
impl Features {
    pub const NONE: Self = Self(0);
    pub fn from_effects(effects: &[Effect]) -> Self {
        Self(
            effects
                .iter()
                .fold(0, |mask, effect| mask | (1 << *effect as u8)),
        )
    }
    pub fn has(self, effect: Effect) -> bool {
        self.0 & (1 << effect as u8) != 0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Caps {
    pub producer: Producer,
    pub max_side: u32,
    pub max_pixels: u64,
    pub max_samples: u32,
    pub max_bounces: u8,
    pub features: Features,
    pub raw_linear: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Manual {
    pub samples: Option<u32>,
    pub bounces: Option<u8>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub document: u64,
    pub geometry: u64,
    pub transforms: u64,
    pub material_bindings: u64,
    pub lights: u64,
    pub camera: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Recipe {
    pub quality: Quality,
    pub size: [u32; 2],
    pub snapshot: Snapshot,
    pub required: Features,
    pub manual: Manual,
    pub allow_qualified_cpu: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Plan {
    pub policy_version: u8,
    pub producer: Producer,
    pub quality: Quality,
    pub snapshot: Snapshot,
    pub size: [u32; 2],
    pub samples: u32,
    pub bounces: u8,
    pub requested: Features,
    pub keep_raw: bool,
    pub filtered_derivative: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reject {
    InvalidSize,
    NoProducer,
    Unsupported(Effect),
    NoLinearMaster,
    ResolutionLimit,
    SampleLimit,
    BounceLimit,
    DispersionNeedsTriplets,
}
fn fit_preview(size: [u32; 2], caps: Caps) -> Option<[u32; 2]> {
    if fits(size, caps) {
        return Some(size);
    }
    let long = size[0].max(size[1]);
    let scale =
        |n: u32| size.map(|s| ((u64::from(s) * u64::from(n) / u64::from(long)) as u32).max(1));
    let (mut low, mut high) = (1, long.min(caps.max_side));
    let mut best = None;
    while low <= high {
        let n = low + (high - low) / 2;
        let s = scale(n);
        if fits(s, caps) {
            best = Some(s);
            match n.checked_add(1) {
                Some(v) => low = v,
                None => break,
            }
        } else {
            high = n - 1;
        }
    }
    best
}
fn fits(s: [u32; 2], c: Caps) -> bool {
    s[0].max(s[1]) <= c.max_side && u64::from(s[0]) * u64::from(s[1]) <= c.max_pixels
}
fn try_plan(recipe: Recipe, caps: Caps) -> Result<Plan, Reject> {
    for effect in [
        Effect::Glass,
        Effect::RoughGlass,
        Effect::Dispersion,
        Effect::Caustics,
        Effect::Adaptive,
        Effect::Denoise,
    ] {
        let glass_implied = effect == Effect::Glass
            && (recipe.required.has(Effect::RoughGlass) || recipe.required.has(Effect::Dispersion));
        if (recipe.required.has(effect) || glass_implied) && !caps.features.has(effect) {
            return Err(Reject::Unsupported(effect));
        }
    }
    if !caps.raw_linear {
        return Err(Reject::NoLinearMaster);
    }
    let size = if recipe.quality == Quality::Preview {
        fit_preview(recipe.size, caps).ok_or(Reject::ResolutionLimit)?
    } else if fits(recipe.size, caps) {
        recipe.size
    } else {
        return Err(Reject::ResolutionLimit);
    };
    let (preferred, bounces) = match recipe.quality {
        Quality::Preview => (24, 4),
        Quality::Studio => (144, 8),
        Quality::Final => (384, 12),
    };
    let spectral = recipe.required.has(Effect::Dispersion);
    let mut samples = recipe
        .manual
        .samples
        .unwrap_or(preferred.min(caps.max_samples));
    if spectral && !samples.is_multiple_of(3) {
        if recipe.manual.samples.is_some() {
            return Err(Reject::DispersionNeedsTriplets);
        }
        samples -= samples % 3;
    }
    if !(1..=caps.max_samples).contains(&samples) {
        return Err(Reject::SampleLimit);
    }
    let glass =
        recipe.required.has(Effect::Glass) || recipe.required.has(Effect::RoughGlass) || spectral;
    let bounces = recipe
        .manual
        .bounces
        .unwrap_or(bounces.min(caps.max_bounces));
    if !((if glass { 3 } else { 1 })..=caps.max_bounces).contains(&bounces) {
        return Err(Reject::BounceLimit);
    }
    Ok(Plan {
        policy_version: 1,
        producer: caps.producer,
        quality: recipe.quality,
        snapshot: recipe.snapshot,
        size,
        samples,
        bounces,
        requested: recipe.required,
        keep_raw: true,
        filtered_derivative: recipe.required.has(Effect::Denoise)
            || (recipe.quality == Quality::Preview && caps.features.has(Effect::Denoise)),
    })
}
pub fn resolve(
    recipe: Recipe,
    penumbra: Option<Caps>,
    qualified_cpu: Option<Caps>,
) -> Result<Plan, Reject> {
    if recipe.size.contains(&0) {
        return Err(Reject::InvalidSize);
    }
    let primary = penumbra
        .filter(|c| c.producer == Producer::Penumbra)
        .map_or(Err(Reject::NoProducer), |c| try_plan(recipe, c));
    if primary.is_ok() || !recipe.allow_qualified_cpu {
        return primary;
    }
    match qualified_cpu
        .filter(|c| c.producer == Producer::QualifiedCpu)
        .map(|c| try_plan(recipe, c))
    {
        Some(Ok(plan)) => Ok(plan),
        _ => primary,
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Invalidate {
    None,
    Transport,
    RefitAndTransport,
    RebuildGeometry,
}
pub fn invalidate(previous: Snapshot, next: Snapshot) -> Invalidate {
    if previous.document != next.document || previous.geometry != next.geometry {
        Invalidate::RebuildGeometry
    } else if previous.transforms != next.transforms {
        Invalidate::RefitAndTransport
    } else if previous != next {
        Invalidate::Transport
    } else {
        Invalidate::None
    }
}
/// A preview or changed CAD snapshot never replaces a final master.
pub fn may_publish_final(
    requested: Plan,
    current_snapshot: Snapshot,
    current_job: u64,
    completing_job: u64,
    cancelled: bool,
) -> bool {
    !cancelled
        && requested.quality != Quality::Preview
        && requested.snapshot == current_snapshot
        && current_job == completing_job
}

#[cfg(test)]
mod tests {
    use super::*;
    fn caps() -> Caps {
        Caps {
            producer: Producer::Penumbra,
            max_side: 1024,
            max_pixels: 524288,
            max_samples: 512,
            max_bounces: 16,
            features: Features::from_effects(&[
                Effect::Glass,
                Effect::RoughGlass,
                Effect::Dispersion,
                Effect::Denoise,
            ]),
            raw_linear: true,
        }
    }
    fn recipe(q: Quality) -> Recipe {
        Recipe {
            quality: q,
            size: [600, 400],
            snapshot: Snapshot {
                document: 1,
                geometry: 2,
                transforms: 3,
                material_bindings: 4,
                lights: 5,
                camera: 6,
            },
            required: Features::NONE,
            manual: Manual {
                samples: None,
                bounces: None,
            },
            allow_qualified_cpu: false,
        }
    }
    #[test]
    fn preview_fits_but_final_never_silently_resizes() {
        let mut r = recipe(Quality::Preview);
        r.size = [3840, 2160];
        let p = resolve(r, Some(caps()), None).unwrap();
        assert_eq!(p.size, [965, 542]);
        assert!(p.keep_raw && p.filtered_derivative);
        r.quality = Quality::Final;
        assert_eq!(resolve(r, Some(caps()), None), Err(Reject::ResolutionLimit));
    }
    #[test]
    fn presets_keep_original_requested_size_and_linear_master() {
        let r = recipe(Quality::Final);
        let p = resolve(r, Some(caps()), None).unwrap();
        assert_eq!((p.size, p.samples, p.bounces), ([600, 400], 384, 12));
        assert!(p.keep_raw && !p.filtered_derivative);
        assert_eq!(
            resolve(
                r,
                Some(Caps {
                    raw_linear: false,
                    ..caps()
                }),
                None
            ),
            Err(Reject::NoLinearMaster)
        );
    }
    #[test]
    fn exact_advanced_controls_are_not_rounded() {
        let mut r = recipe(Quality::Studio);
        r.required = Features::from_effects(&[Effect::Dispersion]);
        r.manual.samples = Some(47);
        assert_eq!(
            resolve(r, Some(caps()), None),
            Err(Reject::DispersionNeedsTriplets)
        );
        r.manual.samples = None;
        assert_eq!(
            resolve(
                r,
                Some(Caps {
                    max_samples: 47,
                    ..caps()
                }),
                None
            )
            .unwrap()
            .samples,
            45
        );
        r.manual.bounces = Some(2);
        assert_eq!(resolve(r, Some(caps()), None), Err(Reject::BounceLimit));
    }
    #[test]
    fn fallback_must_be_explicit_and_support_the_entire_recipe() {
        let mut r = recipe(Quality::Final);
        r.required = Features::from_effects(&[Effect::Caustics]);
        let cpu = Caps {
            producer: Producer::QualifiedCpu,
            features: r.required,
            ..caps()
        };
        assert_eq!(
            resolve(r, Some(caps()), Some(cpu)),
            Err(Reject::Unsupported(Effect::Caustics))
        );
        r.allow_qualified_cpu = true;
        assert_eq!(
            resolve(r, Some(caps()), Some(cpu)).unwrap().producer,
            Producer::QualifiedCpu
        );
        assert_eq!(
            resolve(
                r,
                Some(caps()),
                Some(Caps {
                    features: Features::NONE,
                    ..cpu
                })
            ),
            Err(Reject::Unsupported(Effect::Caustics))
        );
    }
    #[test]
    fn reuse_respects_cad_edit_boundaries_and_stale_result_never_wins() {
        let r = recipe(Quality::Studio);
        let p = resolve(r, Some(caps()), None).unwrap();
        let orig = r.snapshot;
        let new_material = Snapshot {
            material_bindings: 8,
            ..orig
        };
        assert_eq!(invalidate(orig, new_material), Invalidate::Transport);
        assert_eq!(
            invalidate(
                orig,
                Snapshot {
                    transforms: 8,
                    ..orig
                }
            ),
            Invalidate::RefitAndTransport
        );
        assert_eq!(
            invalidate(
                orig,
                Snapshot {
                    geometry: 8,
                    ..orig
                }
            ),
            Invalidate::RebuildGeometry
        );
        assert!(may_publish_final(p, orig, 4, 4, false));
        assert!(!may_publish_final(p, new_material, 4, 4, false));
        assert!(!may_publish_final(p, orig, 5, 4, false));
        assert!(!may_publish_final(p, orig, 4, 4, true));
        assert!(!may_publish_final(
            Plan {
                quality: Quality::Preview,
                ..p
            },
            orig,
            4,
            4,
            false
        ));
    }
    #[test]
    fn fit_handles_extreme_aspects_without_overflow() {
        let s = fit_preview([u32::MAX, 1], caps()).unwrap();
        assert_eq!(s, [1024, 1]);
        assert_eq!(
            fit_preview(
                [1, 1],
                Caps {
                    max_pixels: 0,
                    ..caps()
                }
            ),
            None
        );
    }
}
