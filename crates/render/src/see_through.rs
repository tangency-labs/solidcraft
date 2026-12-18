//! A see-through look (opacity below 1) on a body or face that has no glass settings.
//!
//! Opacity is what the raster preview blends with. A path tracer follows light through glass, so
//! it needs to be told what such a look means: the GPU path tracer's choice is [`SeeThrough`].

use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use solidcraft_viewport::surface::{OpaqueSurface, srgb8_to_linear};

use crate::{ProductScene, transmission::Transmission};

/// What the GPU path tracer renders where a look is see-through and the body has no glass settings.
/// Glass settings always win: none of these touches a body or face that has them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeeThrough {
    /// A thin sheet of glass tinted by the look, [`thin_glass`]; a look that hides more than it
    /// shows (opacity above [`OPAQUE_ABOVE`]) keeps its colour, opaque.
    #[default]
    ThinGlass,
    /// The look's colour, opaque.
    Opaque,
    /// Nothing: the render is refused and names the body.
    Refuse,
}

/// What one see-through look without glass settings is traced as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rendering {
    ThinGlass,
    Opaque,
}

/// The opacity above which [`SeeThrough::ThinGlass`] traces a look opaque. A look of opacity `a`
/// shows `a` of its own colour and `1 - a` of what is behind it. Thin glass has no colour of its
/// own to show, only the tinted view through it; an opaque surface shows only its own colour.
/// Each look is traced as the one that keeps its larger share, so the two meet at one half: a
/// tinted cover at 0.25 is glass, a solder mask at 0.83 stays the colour it has in the viewport
/// rather than turning into dark glass over the inside of its body.
pub const OPAQUE_ABOVE: f64 = 0.5;

impl SeeThrough {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// What a look of this opacity (0 to 1, below 1) is traced as; `None` for [`SeeThrough::Refuse`].
    pub fn rendering(self, opacity: f64) -> Option<Rendering> {
        match self {
            Self::ThinGlass if opacity > OPAQUE_ABOVE => Some(Rendering::Opaque),
            Self::ThinGlass => Some(Rendering::ThinGlass),
            Self::Opaque => Some(Rendering::Opaque),
            Self::Refuse => None,
        }
    }
}

/// The sheet thickness the thin glass of a see-through look is given. A look has no thickness, so
/// its opacity is read as what a 1 mm sheet holds back.
pub const THIN_GLASS_THICKNESS_MM: f64 = 1.0;
/// The refractive index of that glass: the renderer's default for glass.
pub const THIN_GLASS_IOR: f64 = 1.5;

/// The bodies of a scene with a see-through look and no glass settings, on the body or on a face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WithoutGlass<'a> {
    /// The first such body, in scene order.
    pub first: &'a str,
    /// Whether the look is on one of that body's faces rather than on the body.
    pub on_face: bool,
    /// That look's opacity.
    pub opacity: f64,
    /// How many more bodies have such a look.
    pub others: usize,
}

fn lacks(opacity: f64, transmission: Option<Transmission>) -> bool {
    opacity != 1.0 && transmission.is_none()
}

/// Whether any triangle is drawn with the body's own look: a face look replaces it on that
/// face's triangles, so a body whose every face has one never shows its own.
fn shows_own_look(body: &crate::ProductMesh) -> bool {
    let triangles = body.mesh.triangle_count();
    if triangles == 0 {
        return false;
    }
    if body.faces.is_empty() || body.mesh.tri_face.len() < triangles {
        return true;
    }
    let mut faces: Vec<u32> = body.faces.iter().map(|face| face.face).collect();
    faces.sort_unstable();
    body.mesh.tri_face.iter().take(triangles).any(|face| faces.binary_search(face).is_err())
}

/// The opacities of a body's see-through looks without glass settings: its own where a triangle
/// shows it, then its faces'.
fn lacking(body: &crate::ProductMesh) -> impl Iterator<Item = (bool, f64)> + '_ {
    let own = (lacks(body.opacity, body.transmission) && shows_own_look(body)).then_some((false, body.opacity));
    own.into_iter().chain(body.faces.iter().filter(|face| lacks(face.opacity, face.transmission)).map(|face| (true, face.opacity)))
}

/// `None` when every see-through look of the scene has glass settings.
pub fn without_glass(scene: &ProductScene) -> Option<WithoutGlass<'_>> {
    let mut bodies = scene.meshes.iter().filter_map(|body| lacking(body).next().map(|look| (body, look)));
    let (body, (on_face, opacity)) = bodies.next()?;
    Some(WithoutGlass { first: &body.name, on_face, opacity, others: bodies.count() })
}

/// What a job with this `mode` traces the scene's see-through looks without glass settings as:
/// whether any becomes thin glass, and whether any becomes opaque. `(false, false)` when there is
/// no such look, and for [`SeeThrough::Refuse`].
pub fn renderings(scene: &ProductScene, mode: SeeThrough) -> (bool, bool) {
    let mut found = (false, false);
    for (_, opacity) in scene.meshes.iter().flat_map(lacking) {
        match mode.rendering(opacity) {
            Some(Rendering::ThinGlass) => found.0 = true,
            Some(Rendering::Opaque) => found.1 = true,
            None => {}
        }
    }
    found
}

/// The glass a see-through look stands for: a smooth 1 mm sheet of index 1.5 that lets through, at
/// normal incidence and per linear RGB channel, `T = 1 - opacity * (1 - colour)`. That is the part
/// of white light a layer of the look's colour and coverage leaves: all of it at opacity 0, the
/// look's colour at opacity 1. The sheet's absorption is `-ln(T) / 1 mm`, held to the admitted
/// 100 per mm (a channel that would let nothing through lets `e^-100` through).
///
/// `color` is sRGB, as looks are saved; the absorption is linear. `roughness` is kept for the
/// surface record and does not roughen the glass. `None` when the opacity is not within 0..=1.
/// The sheet is a [`Transmission::for_look`] one.
pub fn thin_glass(color: [u8; 3], opacity: f64, roughness: f64) -> Option<(OpaqueSurface, Transmission)> {
    if !(0.0..=1.0).contains(&opacity) {
        return None;
    }
    let linear = Vec3::new(srgb8_to_linear(color[0]), srgb8_to_linear(color[1]), srgb8_to_linear(color[2]));
    let absorption = |channel: f64| {
        let transmittance = 1.0 - opacity * (1.0 - channel);
        // `-ln` of 1 is -0.0 (hence the `+ 0.0`), and of 0 is infinite.
        (-transmittance.ln() / THIN_GLASS_THICKNESS_MM).clamp(0.0, 100.0) + 0.0
    };
    let transmission =
        Transmission::for_look(Vec3::new(absorption(linear.x), absorption(linear.y), absorption(linear.z)), THIN_GLASS_THICKNESS_MM).ok()?;
    let surface = OpaqueSurface::new(linear, 0.0, roughness, THIN_GLASS_IOR).ok()?;
    Some((surface, transmission))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thin_glass_of_a_look_lets_through_what_its_colour_and_coverage_leave() {
        // sRGB 0 and 255 are linear 0 and 1 exactly, so each channel has a closed form.
        let (surface, glass) = thin_glass([255, 0, 255], 0.5, 0.5).unwrap();
        assert_eq!(glass.thin_wall_thickness_mm(), Some(1.0));
        assert_eq!(glass.model(), None);
        assert!(glass.shadow_transmission() && glass.is_for_look());
        assert_eq!(glass, Transmission::for_look(glass.extinction(), 1.0).unwrap());
        assert_ne!(glass, Transmission::new(glass.extinction(), Some(1.0)).unwrap(), "authored glass is held to its boundary rules");
        assert_eq!(surface.dielectric_ior(), 1.5);
        assert_eq!(surface.metallic(), 0.0);
        // T = 1 - 0.5 * (1 - 1) = 1 and T = 1 - 0.5 * (1 - 0) = 0.5.
        let sigma = glass.extinction();
        assert_eq!([sigma.x, sigma.z], [0.0, 0.0]);
        assert!((sigma.y - std::f64::consts::LN_2).abs() < 1e-15);
        let through = glass.attenuation(THIN_GLASS_THICKNESS_MM).unwrap();
        assert!((through.x - 1.0).abs() < 1e-15 && (through.y - 0.5).abs() < 1e-15 && (through.z - 1.0).abs() < 1e-15);

        // A mid grey is converted from sRGB before it is used: sRGB 188 is linear 0.5029 (IEC 61966-2-1).
        let linear = ((188.0_f64 / 255.0 + 0.055) / 1.055).powf(2.4);
        let (surface, glass) = thin_glass([188, 188, 188], 0.25, 0.5).unwrap();
        assert!((surface.base_color().x - linear).abs() < 1e-12);
        assert!((glass.extinction().x - -(1.0 - 0.25 * (1.0 - linear)).ln()).abs() < 1e-12);

        // The ends: opacity 0 is clear glass, and a channel nothing passes is held to the admitted absorption.
        assert_eq!(thin_glass([0, 0, 0], 0.0, 0.5).unwrap().1.extinction(), Vec3::ZERO);
        assert_eq!(thin_glass([0, 255, 0], 1.0, 0.5).unwrap().1.extinction(), Vec3::new(100.0, 0.0, 100.0));
        for opacity in [-0.1, 1.5, f64::NAN, f64::INFINITY] {
            assert_eq!(thin_glass([10, 20, 30], opacity, 0.5), None);
        }
    }

    #[test]
    fn a_look_is_traced_as_what_keeps_its_larger_share_unless_the_job_says_otherwise() {
        use Rendering::{Opaque, ThinGlass};
        // Thin glass up to one half (the library's Glass - Clear and Glass - Smoked), opaque above it.
        for (opacity, expected) in
            [(0.0, ThinGlass), (0.25, ThinGlass), (0.45, ThinGlass), (0.5, ThinGlass), (0.51, Opaque), (0.83, Opaque), (0.999, Opaque)]
        {
            assert_eq!(SeeThrough::ThinGlass.rendering(opacity), Some(expected), "{opacity}");
            assert_eq!(SeeThrough::Opaque.rendering(opacity), Some(Opaque));
            assert_eq!(SeeThrough::Refuse.rendering(opacity), None);
        }
        assert_eq!(SeeThrough::default(), SeeThrough::ThinGlass);
    }
}
