//! Live plugin screens in ray-traced renders: the picture each running screen shows now, laid on
//! its face as a thin textured sheet, so a render of a modelled monitor shows what is on it.
//!
//! The app hands the pictures to the session ([`Session::screen_pictures`]) as it draws them; they
//! are never saved. A render adds one body per picture after the design's own bodies, so the
//! design's bodies keep their indices, and binds the picture as its colour.

use std::sync::Arc;

use solidcraft_geom::prelude::*;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::textures::{BaseColorMode, MAX_TEXTURE_BINDINGS, RuntimeTextures, TextureBinding, TextureMap},
    screen_sheet::screen_sheet,
    texture_input::MapRole,
};

use crate::{Result, Session, params::bad};

/// A screen's picture as the app shows it now, and where it lies.
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenPicture {
    /// The plugin's id.
    pub plugin: String,
    /// The picture's size in pixels and its straight sRGB RGBA, rows top to bottom.
    pub size: [u32; 2],
    pub rgba: Arc<Vec<u8>>,
    /// The pieces it is shown in: each one's corners (bottom left, bottom right, top right, top
    /// left), a hair in front of the face. A flat face has one.
    pub tiles: Vec<[[f32; 3]; 4]>,
    /// The picture's rectangle on the plane it was laid out on: its top left corner, and the
    /// vectors across it (left to right) and down it (top to bottom), in mm.
    pub plane: [[f64; 3]; 3],
}

/// The most pixels a picture may have on a side; larger ones are left out of renders.
const MAX_SIDE: u32 = 1024;

/// Add the session's screen pictures to `scene`, each a body after the design's own, and bind
/// each picture as its body's colour in `textures`. Pictures that don't fit (too many bodies or
/// bindings, a bad size) are left out. Returns the textures to render with.
pub(crate) fn apply(
    s: &Session,
    scene: &mut ProductScene,
    textures: Option<Arc<RuntimeTextures>>,
    filtering: bool,
    command: &str,
) -> Result<Option<Arc<RuntimeTextures>>> {
    if s.screen_pictures.is_empty() {
        return Ok(textures);
    }
    let mut bindings: Vec<TextureBinding> = textures.as_ref().map(|t| t.bindings().to_vec()).unwrap_or_default();
    let filtering = filtering || textures.as_ref().is_some_and(|t| t.filtering());
    let mut added = false;
    for picture in s.screen_pictures.iter() {
        if bindings.len() >= MAX_TEXTURE_BINDINGS || scene.meshes.len() >= solidcraft_render::job::MAX_GPU_PATH_BODIES {
            break;
        }
        let Some((mesh, frame)) = screen_sheet(&picture.tiles, picture.plane) else { continue };
        let Some(png) = encode(picture) else { continue };
        let Ok(map) = TextureMap::new(png, MapRole::BaseColor) else { continue };
        let name = format!("Screen ({})", picture.plugin);
        if scene.meshes.iter().any(|m| m.name == name) {
            continue;
        }
        scene.bounds = scene.bounds.union(&mesh.bounds());
        bindings.push(TextureBinding {
            body_index: scene.meshes.len(),
            body_name: name.clone(),
            frame,
            normal_strength: 1.0,
            base_color: Some(map),
            normal: None,
            roughness: None,
            metallic: None,
            base_color_mode: BaseColorMode::Replace,
            flip_v: false,
        });
        scene.meshes.push(ProductMesh {
            name,
            mesh: Arc::new(mesh),
            color: [255; 3],
            opacity: 1.0,
            surface: None,
            transmission: None,
            faces: Vec::new(),
        });
        added = true;
    }
    if !added {
        return Ok(textures);
    }
    let resources = RuntimeTextures::new(bindings).map_err(|e| bad(command, e.to_string()))?.with_filtering(filtering);
    resources.validate_scene(scene).map_err(|e| bad(command, e.to_string()))?;
    Ok(Some(Arc::new(resources)))
}

/// The picture as an opaque PNG (over black), the form a texture map is admitted in.
fn encode(picture: &ScreenPicture) -> Option<Vec<u8>> {
    let [w, h] = picture.size;
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || picture.rgba.len() != w as usize * h as usize * 4 {
        return None;
    }
    let rgb: Vec<u8> = picture
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| {
            let a = u16::from(p[3]);
            [p[0], p[1], p[2]].map(|c| ((u16::from(c) * a + 127) / 255) as u8)
        })
        .collect();
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, w, h);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&rgb).ok()?;
    }
    Some(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn picture() -> ScreenPicture {
        // A 2 x 1 picture, red then green, on a 40 x 20 rectangle facing -Y at y = -0.1.
        ScreenPicture {
            plugin: "arcade".into(),
            size: [2, 1],
            rgba: Arc::new(vec![255, 0, 0, 255, 0, 255, 0, 255]),
            tiles: vec![[[0.0, -0.1, 0.0], [40.0, -0.1, 0.0], [40.0, -0.1, 20.0], [0.0, -0.1, 20.0]]],
            plane: [[0.0, -0.1, 20.0], [40.0, 0.0, 0.0], [0.0, 0.0, -20.0]],
        }
    }

    #[test]
    fn a_screen_picture_is_admitted_as_an_opaque_colour_map() {
        let map = TextureMap::new(encode(&picture()).unwrap(), MapRole::BaseColor).unwrap();
        assert_eq!(map.dimensions(), [2, 1]);
        let mut wrong = picture();
        wrong.rgba = Arc::new(vec![0; 7]);
        assert!(encode(&wrong).is_none(), "bytes that don't match the size are left out");
    }

    /// A render gets one more body for a running screen, after the design's own, with its picture
    /// bound as that body's colour; without screens nothing changes.
    #[test]
    fn a_render_adds_a_textured_sheet_for_each_screen() {
        let mut s = Session::default();
        s.execute("solid.box", &serde_json::json!({"length": 40, "width": 20, "height": 20, "corner": [0, 0, 0]})).unwrap();
        let mut scene = crate::product_scene::extract(&s).unwrap();
        let bodies = scene.meshes.len();
        assert!(apply(&s, &mut scene, None, false, "test").unwrap().is_none(), "no screens, no textures");
        assert_eq!(scene.meshes.len(), bodies);
        s.screen_pictures = Arc::new(vec![picture()]);
        let textures = apply(&s, &mut scene, None, false, "test").unwrap().unwrap();
        assert_eq!(scene.meshes.len(), bodies + 1);
        assert_eq!(textures.bindings().len(), 1);
        assert_eq!(textures.bindings()[0].body_index, bodies);
        assert_eq!(scene.meshes[bodies].name, "Screen (arcade)");
    }
}
