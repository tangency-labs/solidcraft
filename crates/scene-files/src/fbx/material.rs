//! An FBX file's materials, textures and images.

use super::preset::{Alpha, Looks};
use super::tree::{Element, Value};
use super::write::{Objects, color, el, int, number, one, p, settings, vector};
use crate::scene::Names;
use crate::{Channel, Map, Material, Pick, Texture};

/// The class of a 3ds Max Physical Material, by which readers know one.
pub(super) const PHYSICAL: [i64; 2] = [0x3d6b_1cec, 0xdead_c001 - (1 << 32)];

/// Each image's object and file name.
pub(super) fn videos(textures: &[Texture], out: &mut Objects) -> Vec<(i64, String)> {
    let mut names = Names::default();
    textures
        .iter()
        .map(|t| {
            let file = names.image(&t.file);
            let body = vec![
                one("Type", "Clip"),
                settings(vec![p("Path", "KString", "XRefUrl", "", [file.as_str().into()])]),
                one("UseMipMap", 0),
                one("Filename", file.as_str()),
                one("RelativeFilename", file.as_str()),
            ];
            let content = (!t.bytes.is_empty()).then(|| one("Content", Value::Raw(t.bytes.to_vec())));
            (out.add("Video", "Video", &t.name, "Clip", body.into_iter().chain(content).collect()), file)
        })
        .collect()
}

/// Writes a material: FBX's Phong one, and beside its numbers those of a physical material when
/// `looks` asks for them.
pub(super) fn write_material(m: &Material, looks: Looks, images: &[(i64, String)], out: &mut Objects, notes: &mut Vec<String>) -> i64 {
    // How bright the light is, and its colour at full brightness.
    let strength = m.emission.iter().copied().fold(0.0, f64::max);
    let light = if strength > 0.0 { m.emission.map(|v| v / strength) } else { [0.0; 3] };
    let shine = (1.0 - m.roughness) * (1.0 - m.roughness) * 100.0;
    let bump = m.maps.get(&Channel::Normal).map_or(1.0, |map| map.strength);
    let model = if looks == Looks::Phong { "Phong" } else { "unknown" };
    let mut list = vec![
        p("ShadingModel", "KString", "", "", [model.into()]),
        color("EmissiveColor", light),
        number("EmissiveFactor", strength),
        color("AmbientColor", [0.0; 3]),
        number("AmbientFactor", 0.0),
        color("DiffuseColor", m.color),
        number("DiffuseFactor", 1.0),
        color("TransparentColor", [1.0; 3]),
        number("TransparencyFactor", 1.0 - m.faded()),
        number("Opacity", m.faded()),
        number("BumpFactor", bump),
        color("SpecularColor", [1.0; 3]),
        number("SpecularFactor", 0.25),
        number("Shininess", shine),
        number("ShininessExponent", shine),
        color("ReflectionColor", [1.0; 3]),
        number("ReflectionFactor", m.metallic),
    ];
    if let Looks::Physical { alpha } = looks {
        list.extend(physical(m, alpha, light, strength));
    }
    let body = vec![one("Version", 102), one("ShadingModel", model), one("MultiLayer", 0), settings(list)];
    let id = out.add("Material", "Material", &m.name, "", body);
    for (channel, map) in &m.maps {
        let drives = match channel {
            Channel::Color => "DiffuseColor",
            Channel::Opacity => "TransparencyFactor",
            Channel::Metallic => "ReflectionFactor",
            Channel::Roughness => "ShininessExponent",
            Channel::Normal => "NormalMap",
            Channel::Emission => "EmissiveColor",
            Channel::Occlusion => "AmbientFactor",
        };
        let alpha = *channel == Channel::Opacity && map.pick == Pick::Alpha;
        if map.invert || !(map.pick == Pick::Color || alpha) {
            notes.push(format!("a texture of \"{}\" holds several values in one image, which FBX can't say: check it in the other program", m.name));
        }
        if *channel == Channel::Opacity && map.pick == Pick::Color {
            notes.push(format!(
                "\"{}\" is as opaque as an image is bright, which Blender and Unity don't read from FBX: they use the image's alpha",
                m.name
            ));
        }
        if let Some((video, file)) = images.get(map.texture) {
            let texture = write_texture(map, *channel, file, out);
            out.link(*video, texture, None);
            out.link(texture, id, Some(drives));
            if looks != Looks::Phong {
                out.link(texture, id, Some(&parameter(physical_map(*channel))));
            }
        }
    }
    id
}

/// A setting of a physical material.
pub(super) fn parameter(name: &str) -> String {
    format!("3dsMax|Parameters|{name}")
}

/// The setting of a physical material that a channel's image drives.
fn physical_map(channel: Channel) -> &'static str {
    match channel {
        Channel::Color => "base_color_map",
        Channel::Opacity => "cutout_map",
        Channel::Metallic => "metalness_map",
        Channel::Roughness => "roughness_map",
        Channel::Normal => "bump_map",
        Channel::Emission => "emit_color_map",
        // It has none for occlusion.
        Channel::Occlusion => "ao_map",
    }
}

/// The channel whose image drives the setting `name` of a physical material.
pub(super) fn physical_channel(name: &str) -> Option<Channel> {
    let own = name.strip_prefix("3dsMax|Parameters|")?;
    [Channel::Color, Channel::Opacity, Channel::Metallic, Channel::Roughness, Channel::Normal, Channel::Emission, Channel::Occlusion]
        .into_iter()
        .find(|channel| physical_map(*channel) == own)
}

/// The settings of a physical material, laid out as 3ds Max writes them.
fn physical(m: &Material, alpha: Alpha, light: [f64; 3], strength: f64) -> Vec<Element> {
    let real = |name: &str, value: f64| p(&parameter(name), "Float", "", "A", [value.into()]);
    let color = |name: &str, [r, g, b]: [f64; 3]| p(&parameter(name), "ColorAndAlpha", "", "A", [r, g, b, 1.0].map(Value::from));
    let flag = |name: &str| p(&parameter(name), "Bool", "", "A", [0i64.into()]);
    let group = |name: &str| p(name, "Compound", "", "", []);
    let [class, sort] = PHYSICAL;
    let mut list = vec![
        group("3dsMax"),
        int("3dsMax|ClassIDa", class),
        int("3dsMax|ClassIDb", sort),
        int("3dsMax|SuperClassID", 3072),
        group("3dsMax|Parameters"),
        p(&parameter("material_mode"), "Integer", "", "A", [1i64.into()]),
        real("base_weight", 1.0),
        color("base_color", m.color),
        real("reflectivity", 1.0),
        color("refl_color", [1.0; 3]),
        real("roughness", m.roughness),
        flag("roughness_inv"),
        real("metalness", m.metallic),
        color("trans_color", m.color),
        real("trans_depth", 0.0),
        real("trans_roughness", m.roughness),
        flag("trans_roughness_inv"),
        real("trans_ior", m.ior),
        real("emission", strength),
        color("emit_color", light),
        real("bump_map_amt", m.maps.get(&Channel::Normal).map_or(1.0, |map| map.strength)),
    ];
    match alpha {
        Alpha::Cutout => list.extend([real("cutout", m.opacity), real("transparency", m.transmission)]),
        Alpha::Transparency => list.push(real("transparency", 1.0 - m.faded())),
    }
    list
}

/// Where a material's alpha comes from in a texture, as FBX numbers it.
pub(super) const ALPHA_FROM_BRIGHTNESS: i64 = 1;
const ALPHA_FROM_ALPHA: i64 = 2;

fn write_texture(map: &Map, channel: Channel, file: &str, out: &mut Objects) -> i64 {
    // The file places the texture on the coordinates, so its size is one over the repeats.
    let size = map.scale.map(|s| if s == 0.0 { 1.0 } else { 1.0 / s });
    let (alpha, alpha_name) = match (map.pick, channel) {
        (Pick::Alpha, _) => (ALPHA_FROM_ALPHA, "Alpha_Black"),
        (Pick::Color, Channel::Opacity) => (ALPHA_FROM_BRIGHTNESS, "Alpha_Intensity"),
        _ => (0, "None"),
    };
    let list = vec![
        p("AlphaSource", "enum", "", "", [alpha.into()]),
        p("CurrentTextureBlendMode", "enum", "", "", [0i64.into()]),
        p("UVSet", "KString", "", "", [map.uv.as_deref().unwrap_or("default").into()]),
        p("UseMaterial", "bool", "", "", [1i64.into()]),
        vector("Translation", "Vector", [map.offset[0], map.offset[1], 0.0]),
        vector("Rotation", "Vector", [0.0, 0.0, map.turn.to_degrees()]),
        vector("Scaling", "Vector", [size[0], size[1], 1.0]),
    ];
    let title = |label: &str| Value::Text(format!("{file}\0\u{1}{label}").into_bytes());
    let body = vec![
        one("Type", "TextureVideoClip"),
        one("Version", 202),
        one("TextureName", title("Texture")),
        settings(list),
        one("Media", title("Video")),
        one("FileName", file),
        one("RelativeFilename", file),
        el("ModelUVTranslation", vec![map.offset[0].into(), map.offset[1].into()]),
        el("ModelUVScaling", vec![size[0].into(), size[1].into()]),
        one("Texture_Alpha_Source", alpha_name),
        el("Cropping", vec![0i64.into(); 4]),
    ];
    out.add("Texture", "Texture", file, "", body)
}
