//! The surface analysis hooks a surface modeller drives, drawn headless with the viewport's
//! pipelines: the zebra's bars along a direction of the caller's (+Z stands them upright, as the
//! picture always was; +X lays them down, turning the stripes a quarter turn) and its white
//! share; the isophotes and the light line, which follow the light and not the view; and a mesh
//! coloured by its vertices' values. Skipped, with the reason printed, on a
//! machine without a GPU adapter (`SOLIDCRAFT_REQUIRE_GPU=1` makes that a failure).
// Display only: drawing, colour and interaction maths that never reaches a design, so the
// platform's libm is fine here (the workspace bans it elsewhere, #13866).
#![allow(clippy::disallowed_methods)]
// Test helpers outside #[test] functions print what they skip or measure; clippy.toml
// `allow-print-in-tests` covers only #[test] functions and #[cfg(test)] code.
#![allow(clippy::print_stderr)]

use solidcraft_color::AnalysisColors;
use solidcraft_engine::geom::Mesh;
use solidcraft_kernel_api::Vec3;
use solidcraft_viewport::vec::Vec3Ops;
use solidcraft_viewport::{AnalysisMode, Camera, Rgb, Scene, SceneAnalysis, SceneMesh, StandardView};
use solidcraft_viewport_gpu::GpuError;
use solidcraft_viewport_gpu::capture::{self, Capturer};
use std::sync::Arc;

fn capturer() -> Option<&'static Capturer> {
    match capture::shared(solidcraft_gpu::env::policy().unwrap_or_else(|e| panic!("{e}"))) {
        Ok(c) => Some(c),
        Err(e @ GpuError::NoAdapter(_)) if std::env::var_os("SOLIDCRAFT_REQUIRE_GPU").is_none() => {
            eprintln!("skipping: {e}");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

const SIDE: u32 = 200;

/// A sphere of radius 15 about the origin, 48 rings of 96 quads.
fn sphere() -> Mesh {
    let (rings, around) = (48u32, 96u32);
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    for i in 0..=rings {
        let lat = std::f64::consts::PI * (f64::from(i) / f64::from(rings) - 0.5);
        for j in 0..=around {
            let lon = std::f64::consts::TAU * f64::from(j) / f64::from(around);
            let n = Vec3::new(lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin());
            normals.push(n);
            positions.push(Vec3::new(15.0 * n.x, 15.0 * n.y, 15.0 * n.z));
        }
    }
    let at = |i: u32, j: u32| i * (around + 1) + j;
    let mut triangles = Vec::new();
    for i in 0..rings {
        for j in 0..around {
            triangles.push([at(i, j), at(i, j + 1), at(i + 1, j + 1)]);
            triangles.push([at(i, j), at(i + 1, j + 1), at(i + 1, j)]);
        }
    }
    let tri_face = vec![0; triangles.len()];
    Mesh { positions, normals, triangles, tri_face, ..Default::default() }
}

/// The design's radius the pictures are framed for.
const RADIUS: f64 = 40.0;

/// The front view the pictures are taken from.
fn camera() -> Camera {
    let mut cam = Camera { distance: 62.5, fov: 0.0, ..Default::default() };
    cam.set_view(StandardView::Front);
    cam
}

/// Where world point `p` lands in the picture, in pixels (the camera's own projection: the
/// tests find what they look at where it is drawn, not by an assumed framing).
fn screen(p: Vec3) -> (f64, f64) {
    let (x, y, _) = camera().to_screen(p, f64::from(SIDE), f64::from(SIDE), RADIUS).unwrap();
    (x, y)
}

/// The sphere's centre and radius in the picture, in pixels.
fn disc() -> (f64, f64, f64) {
    let (cx, cy) = screen(Vec3::new(0.0, 0.0, 0.0));
    let (rx, _) = screen(Vec3::new(15.0, 0.0, 0.0));
    (cx, cy, (rx - cx).abs())
}

/// `mesh` (with `values` at its positions) shaded by `mode`, seen from the front.
fn picture(c: &Capturer, mesh: Mesh, values: Option<Vec<f32>>, mode: AnalysisMode) -> Vec<u8> {
    picture_with_colors(c, mesh, values, mode, AnalysisColors::DEFAULT)
}

fn picture_with_colors(c: &Capturer, mesh: Mesh, values: Option<Vec<f32>>, mode: AnalysisMode, colors: AnalysisColors) -> Vec<u8> {
    let body = SceneMesh { values: values.map(Arc::new), ..SceneMesh::solid(Arc::new(mesh), Rgb(160, 165, 175)) };
    let scene = Scene { meshes: vec![body], radius: RADIUS, analysis: Some(SceneAnalysis { mode, colors }), ..Default::default() };
    c.rgba(&scene, &camera(), SIDE, SIDE).unwrap()
}

fn pixel(img: &[u8], x: u32, y: u32) -> [u8; 4] {
    let at = ((y * SIDE + x) * 4) as usize;
    img.get(at..at + 4).and_then(|p| p.try_into().ok()).unwrap_or_default()
}

/// 1 for a white stripe's pixel, 0 for a black one's, None between.
fn shade(p: [u8; 4]) -> Option<u8> {
    if p[0] > 225 && p[1] > 225 && p[2] > 225 {
        Some(1)
    } else if p[0] < 40 && p[1] < 40 && p[2] < 40 {
        Some(0)
    } else {
        None
    }
}

/// The shade of an isophote pattern where the surface's normal is `n`: 1 white, 0 black, None too
/// near the edge between two bands to tell in a picture of [`SIDE`] pixels. Written from the
/// definition (equal bands of `n · light`, white about each whole number), not from the shader.
fn isophote_shade(n: Vec3, light: Vec3, stripes: f64) -> Option<u8> {
    let bands = n.dot(light) * stripes / 2.0;
    let off = (bands - bands.round()).abs();
    ((off - 0.25).abs() > 0.08).then_some(u8::from(off < 0.25))
}

/// Unit normals spread evenly over a sphere, 3° and more apart.
fn normals() -> Vec<Vec3> {
    let mut out = Vec::new();
    for i in 1..30 {
        let lat = (f64::from(i) * 6.0 - 90.0).to_radians();
        for j in 0..60 {
            let lon = (f64::from(j) * 6.0).to_radians();
            out.push(Vec3::new(lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin()));
        }
    }
    out
}

/// `scene` seen by `cam`, and the shade it shows at world point `p`.
fn view_of(c: &Capturer, mesh: Mesh, mode: AnalysisMode, cam: Camera) -> impl Fn(Vec3) -> Option<u8> {
    let scene = Scene {
        meshes: vec![SceneMesh::solid(Arc::new(mesh), Rgb(160, 165, 175))],
        radius: RADIUS,
        analysis: Some(SceneAnalysis { mode, colors: AnalysisColors::DEFAULT }),
        ..Default::default()
    };
    let img = c.rgba(&scene, &cam, SIDE, SIDE).unwrap();
    move |p| {
        let (x, y, _) = cam.to_screen(p, f64::from(SIDE), f64::from(SIDE), RADIUS)?;
        shade(pixel(&img, x as u32, y as u32))
    }
}

/// One straight light: the line through `through` along `direction`, and its band's width.
#[derive(Clone, Copy)]
struct Light {
    direction: Vec3,
    through: Vec3,
    width: f64,
}

impl Light {
    fn mode(self) -> AnalysisMode {
        AnalysisMode::LightLine { direction: self.direction, through: self.through, width: self.width, parallel: None }
    }

    /// Whether the light's band lies on surface point `p` with the normal `n`, None where it does
    /// for a band an eighth narrower and doesn't for one an eighth wider: too near its edge to
    /// tell in a picture of [`SIDE`] pixels. Written from the definition, not from the shader: a
    /// ray leaves the surface along its normal, and the nearest it comes to the light counts.
    fn meets(self, p: Vec3, n: Vec3) -> Option<bool> {
        let gap = |t: f64| (p + n * t - self.through).cross(self.direction).len();
        // The gap falls and then rises along the ray, so thirds close in on its least.
        let (mut near, mut far) = (0.0, 1e3);
        for _ in 0..200 {
            let (a, b) = (near + (far - near) / 3.0, far - (far - near) / 3.0);
            if gap(a) < gap(b) { far = b } else { near = a }
        }
        let gap = gap(near) / (0.5 * self.width);
        ((gap - 1.0).abs() > 0.125).then_some(gap < 1.0)
    }
}

/// The view from a standard side.
fn from(side: StandardView) -> Camera {
    let mut cam = camera();
    cam.set_view(side);
    cam
}

/// `bodies` seen by `cam`, and the pixel at world point `p`.
fn pixels_of(c: &Capturer, bodies: Vec<SceneMesh>, clip: Vec<(Vec3, f64)>, light: Light, cam: Camera) -> impl Fn(Vec3) -> [u8; 4] {
    let analysis = Some(SceneAnalysis { mode: light.mode(), colors: AnalysisColors::DEFAULT });
    let scene = Scene { meshes: bodies, radius: RADIUS, clip, analysis, ..Default::default() };
    let img = c.rgba(&scene, &cam, SIDE, SIDE).unwrap();
    move |p| {
        let (x, y, _) = cam.to_screen(p, f64::from(SIDE), f64::from(SIDE), RADIUS).unwrap();
        pixel(&img, x as u32, y as u32)
    }
}

fn solid(mesh: Mesh) -> Vec<SceneMesh> {
    vec![SceneMesh::solid(Arc::new(mesh), Rgb(160, 165, 175))]
}

/// Whether a pixel is the light line's: white, where the rest of the body is a middle grey.
fn bright(p: [u8; 4]) -> bool {
    let white = p[..3].iter().all(|&v| v > 225);
    assert!(white || p[..3].iter().all(|&v| (50..200).contains(&v)), "neither the line nor the body beside it: {p:?}");
    white
}

/// A cylinder of radius 10 about Z from -15 to 15, with its two flat ends, `around` corners each.
fn cylinder(around: u32) -> Mesh {
    let mut mesh = Mesh::default();
    let up = Vec3::Z;
    let ring = |mesh: &mut Mesh, z: f64, r: f64, normal: Option<Vec3>| {
        for j in 0..=around {
            let lon = std::f64::consts::TAU * f64::from(j) / f64::from(around);
            let side = Vec3::new(lon.cos(), lon.sin(), 0.0);
            mesh.positions.push(side * r + up * z);
            mesh.normals.push(normal.unwrap_or(side));
        }
    };
    ring(&mut mesh, -15.0, 0.0, Some(-up));
    ring(&mut mesh, -15.0, 10.0, Some(-up));
    ring(&mut mesh, -15.0, 10.0, None);
    ring(&mut mesh, 15.0, 10.0, None);
    ring(&mut mesh, 15.0, 10.0, Some(up));
    ring(&mut mesh, 15.0, 0.0, Some(up));
    for i in [0, 2, 4] {
        for j in 0..around {
            let at = |i: u32, j: u32| i * (around + 1) + j;
            mesh.triangles.push([at(i, j), at(i, j + 1), at(i + 1, j + 1)]);
            mesh.triangles.push([at(i, j), at(i + 1, j + 1), at(i + 1, j)]);
        }
    }
    mesh.tri_face = vec![0; mesh.triangles.len()];
    mesh
}

/// How often the stripes change along the sphere's middle row (`across`) or column, within it.
fn changes(img: &[u8], across: bool) -> usize {
    let (cx, cy, r) = disc();
    let reach = 0.9 * r;
    let mut last = None;
    let mut count = 0;
    for k in 0..(2.0 * reach) as u32 {
        let at = f64::from(k) - reach;
        let (x, y) = if across { (cx + at, cy) } else { (cx, cy + at) };
        let p = pixel(img, x.round() as u32, y.round() as u32);
        if let Some(s) = shade(p) {
            if last.is_some_and(|l| l != s) {
                count += 1;
            }
            last = Some(s);
        }
    }
    count
}

fn zebra(direction: Vec3, width: f64) -> AnalysisMode {
    AnalysisMode::Zebra { stripes: 8.0, direction, width }
}

/// Upright bars (+Z, the picture as it always was) stripe the sphere across the view and not
/// down its middle; bars along X turn the stripes a quarter turn.
#[test]
fn the_bars_direction_turns_the_stripes() {
    let Some(c) = capturer() else { return };
    let upright = picture(c, sphere(), None, zebra(Vec3::new(0.0, 0.0, 1.0), 0.5));
    let (row, column) = (changes(&upright, true), changes(&upright, false));
    assert!(row >= 4 && row > 2 * column, "upright bars: {row} changes across, {column} down");
    let lying = picture(c, sphere(), None, zebra(Vec3::new(1.0, 0.0, 0.0), 0.5));
    let (row, column) = (changes(&lying, true), changes(&lying, false));
    assert!(column >= 4 && column > 2 * row, "bars along X: {row} changes across, {column} down");
}

/// The white share of a period: 0.8 shows more white than 0.2.
#[test]
fn the_white_share_widens_the_white_stripes() {
    let Some(c) = capturer() else { return };
    // White pixels on the sphere only: the background is no stripe (its light part counted
    // as white before).
    let (cx, cy, r) = disc();
    let white = |width: f64| {
        let img = picture(c, sphere(), None, zebra(Vec3::new(0.0, 0.0, 1.0), width));
        let mut count = 0;
        for y in 0..SIDE {
            for x in 0..SIDE {
                let (dx, dy) = (f64::from(x) - cx, f64::from(y) - cy);
                if dx * dx + dy * dy < 0.81 * r * r && shade(pixel(&img, x, y)) == Some(1) {
                    count += 1;
                }
            }
        }
        count
    };
    let (narrow, wide) = (white(0.2), white(0.8));
    assert!(wide > 2 * narrow, "white pixels: {narrow} at 0.2, {wide} at 0.8");
}

/// Isophotes with the light along Z ring a sphere at equal heights: every point shows the shade
/// its height gives, whatever its longitude.
#[test]
fn isophotes_ring_a_sphere_at_equal_heights() {
    let Some(c) = capturer() else { return };
    let (light, stripes) = (Vec3::Z, 6.0);
    let shown = view_of(c, sphere(), AnalysisMode::Isophotes { stripes, light }, camera());
    let (mut black, mut white) = (0, 0);
    for n in normals().into_iter().filter(|n| n.dot(camera().back()) > 0.6) {
        let Some(want) = isophote_shade(n, light, stripes) else { continue };
        assert_eq!(shown(n * 15.0), Some(want), "at height {} on the sphere, normal {n:?}", 15.0 * n.z);
        if want == 1 { white += 1 } else { black += 1 }
    }
    assert!(black > 50 && white > 50, "{black} black, {white} white points");
}

/// The same place on the model shows the same shade from two views 35° and more apart, where the
/// reflection's stripes have moved.
#[test]
fn isophotes_stay_on_the_model_as_the_view_turns() {
    let Some(c) = capturer() else { return };
    let front = camera();
    let turned = Camera { yaw: front.yaw + 0.6, pitch: front.pitch + 0.3, ..front };
    assert!(front.back().dot(turned.back()) < 35.0_f64.to_radians().cos());
    let (light, stripes) = (Vec3::new(1.0, -2.0, 3.0).normalized().unwrap(), 6.0);
    let places: Vec<Vec3> = normals().into_iter().filter(|n| [front, turned].iter().all(|cam| n.dot(cam.back()) > 0.6)).collect();
    let isophotes = AnalysisMode::Isophotes { stripes, light };
    let (first, second) = (view_of(c, sphere(), isophotes, front), view_of(c, sphere(), isophotes, turned));
    let mut seen = [0, 0];
    for &n in &places {
        let Some(want) = isophote_shade(n, light, stripes) else { continue };
        assert_eq!((first(n * 15.0), second(n * 15.0)), (Some(want), Some(want)), "normal {n:?}");
        seen[usize::from(want)] += 1;
    }
    assert!(seen.iter().all(|&count| count > 30), "{seen:?} black and white places");

    let reflection = zebra(Vec3::Z, 0.5);
    let (first, second) = (view_of(c, sphere(), reflection, front), view_of(c, sphere(), reflection, turned));
    let moved = places.iter().filter(|&&n| first(n * 15.0).zip(second(n * 15.0)).is_some_and(|(a, b)| a != b)).count();
    assert!(moved * 5 > places.len(), "the reflection moved at {moved} of {} places", places.len());
}

/// A ⌀20 rod with a round end: the two meet tangentially with different curvature, so the lines
/// run on across the join (the shade beside it is the same on both sides) but bend there: they
/// run straight along the rod and turn away on the round end.
#[test]
fn isophotes_bend_but_do_not_break_where_a_rod_meets_its_round_end() {
    let Some(c) = capturer() else { return };
    let around = 96u32;
    // Each ring's height, radius and the slope of its normal, from the rod's foot to the tip.
    let foot = std::iter::once((-15.0, 10.0, 0.0));
    let cap = (0..=24).map(|k| (f64::from(k) * 3.75).to_radians()).map(|lat| (10.0 * lat.sin(), 10.0 * lat.cos(), lat));
    let mut mesh = Mesh::default();
    for (z, r, lat) in foot.chain(cap) {
        for j in 0..=around {
            let lon = std::f64::consts::TAU * f64::from(j) / f64::from(around);
            mesh.positions.push(Vec3::new(r * lon.cos(), r * lon.sin(), z));
            mesh.normals.push(Vec3::new(lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin()));
        }
    }
    for i in 0..25 {
        for j in 0..around {
            let at = |i: u32, j: u32| i * (around + 1) + j;
            mesh.triangles.push([at(i, j), at(i, j + 1), at(i + 1, j + 1)]);
            mesh.triangles.push([at(i, j), at(i + 1, j + 1), at(i + 1, j)]);
        }
    }
    mesh.tri_face = vec![0; mesh.triangles.len()];

    let (light, stripes) = (Vec3::new(2.0, -1.0, 2.0).normalized().unwrap(), 6.0);
    let shown = view_of(c, mesh, AnalysisMode::Isophotes { stripes, light }, camera());
    let (mut black, mut white, mut bent) = (0, 0, 0);
    for step in -26..=26 {
        // Across the side the front view sees.
        let lon = (f64::from(step) * 2.0 - 90.0).to_radians();
        let side = Vec3::new(lon.cos(), lon.sin(), 0.0);
        let on_cap = |lat: f64| side * lat.cos() + Vec3::Z * lat.sin();
        let Some(want) = isophote_shade(side, light, stripes) else { continue };
        if want == 1 {
            white += 1
        } else {
            black += 1
        }
        for z in [-14.0, -7.0, -0.4] {
            assert_eq!(shown(side * 10.0 + Vec3::Z * z), Some(want), "straight along the rod, {step} at {z}");
        }
        assert_eq!(shown(on_cap(0.04) * 10.0), Some(want), "just past the join, {step}");
        // Here the light's height adds 0.59 bands, about half the way to the same shade again.
        let high = on_cap(0.3);
        if let Some(turned) = isophote_shade(high, light, stripes) {
            assert_eq!(shown(high * 10.0), Some(turned), "on the round end, {step}");
            bent += usize::from(turned != want);
        }
    }
    assert!(black > 5 && white > 5, "{black} black, {white} white");
    assert!(bent > 25, "the lines turn away on the round end: {bent} places changed");
}

/// At y = 50 the normal from (6, 8) on the radius-10 cylinder reaches x = 37.5.
/// The same two outer lights therefore hit x = ±6 with either spacing. Only an odd
/// count has a line in the middle. Neither the camera nor reversing Z moves the row.
#[test]
fn zebra_parallel_lights_are_centred_on_the_cylinder_in_both_views() {
    let Some(c) = capturer() else { return };
    let back = from(StandardView::Back);
    let turned = Camera { yaw: back.yaw + 0.2, pitch: 0.12, ..back };
    for (count, spacing_mm) in [(2, 75.0), (3, 37.5)] {
        for (cam, direction) in [(back, Vec3::Z), (turned, -Vec3::Z)] {
            let mode = AnalysisMode::LightLine {
                direction,
                through: Vec3::new(0.0, 50.0, 0.0),
                width: 5.0,
                parallel: Some(solidcraft_viewport::ParallelLights { count, spacing_mm }),
            };
            let scene = Scene {
                meshes: solid(cylinder(192)),
                radius: RADIUS,
                analysis: Some(SceneAnalysis { mode, colors: AnalysisColors::DEFAULT }),
                ..Default::default()
            };
            let img = c.rgba(&scene, &cam, SIDE, SIDE).unwrap();
            for (x, y, want) in [(-6.0, 8.0, true), (6.0, 8.0, true), (0.0, 10.0, count == 3), (2.8, 9.6, false), (8.0, 6.0, false)] {
                for z in [-8.0, 0.0, 8.0] {
                    let p = Vec3::new(x, y, z);
                    let (u, v, _) = cam.to_screen(p, f64::from(SIDE), f64::from(SIDE), RADIUS).unwrap();
                    assert_eq!(bright(pixel(&img, u as u32, v as u32)), want, "{count} lights at {p:?} along {direction:?}");
                }
            }
        }
    }
}

/// A cylinder of radius 10 about Z and a light along Z through (0, 50, 0): the highlight is the
/// straight line x = 0, y = 10, the same width all the way up, and the far side has none. Where
/// along the light the given point lies makes no difference.
#[test]
fn a_light_line_along_a_cylinder_is_one_straight_line_on_the_near_side() {
    let Some(c) = capturer() else { return };
    let light = Light { direction: Vec3::Z, through: Vec3::new(0.0, 50.0, 0.0), width: 20.0 };
    let near = pixels_of(c, solid(cylinder(192)), Vec::new(), light, from(StandardView::Back));
    let far = pixels_of(c, solid(cylinder(192)), Vec::new(), light, from(StandardView::Front));
    let along = Light { through: Vec3::new(0.0, 50.0, -400.0), ..light };
    let same = pixels_of(c, solid(cylinder(192)), Vec::new(), along, from(StandardView::Back));
    let (mut on, mut off) = (0, 0);
    for step in -30i32..=30 {
        let turn = (f64::from(step) * 2.0).to_radians();
        let n = Vec3::new(turn.sin(), turn.cos(), 0.0);
        for z in [-14.0, -8.0, 0.0, 5.0, 14.0] {
            let p = n * 10.0 + Vec3::Z * z;
            // The normal's line passes the light at 50 sin(turn), so the band ends at 11.5 degrees.
            let Some(want) = light.meets(p, n) else { continue };
            assert_eq!(want, step.abs() <= 5, "{step}");
            assert_eq!(bright(near(p)), want, "{} degrees off the light at {z}", step * 2);
            assert_eq!(near(p), same(p), "the point given along the light");
            assert!(!bright(far(-p)), "no second line on the far side, {step} at {z}");
            if want { on += 1 } else { off += 1 }
        }
    }
    assert!(on >= 50 && off >= 200, "{on} on the line, {off} beside it");
}

/// A slanted light is the same light from each of its points, near or 1e8 mm along it: the picture
/// is the same, pixel by pixel. The line shows on it, so a light that moved would be seen.
#[test]
fn a_slanted_light_line_is_the_same_from_any_of_its_points() {
    let Some(c) = capturer() else { return };
    let direction = Vec3::new(1.0, 1.0, 1.0).normalized().unwrap();
    let light = Light { direction, through: Vec3::new(0.0, 50.0, 0.0), width: 5.0 };
    let picture = |along: f64| {
        let light = Light { through: light.through + direction * along, ..light };
        let at = pixels_of(c, solid(cylinder(192)), Vec::new(), light, from(StandardView::Back));
        let place = |k: i32| f64::from(k) * 0.25;
        (-36..=36).flat_map(|x| (-56..=56).map(move |z| (x, z))).map(|(x, z)| at(Vec3::new(place(x), 0.0, place(z)))).collect::<Vec<_>>()
    };
    let given = picture(0.0);
    let lit = given.iter().filter(|p| bright(**p)).count();
    assert!(lit > 100 && lit < given.len() / 2, "{lit} of {} places on the line", given.len());
    for along in [-70.0, 1e4, 1e8, -1.7e8] {
        assert!(picture(along) == given, "another picture with the point {along} mm along the light");
    }
}

/// A band narrower than a pixel is still one unbroken line of a pixel or two: 0.01 mm on the
/// cylinder's side, where a pixel is well over ten times as wide.
#[test]
fn a_light_line_finer_than_a_pixel_stays_unbroken() {
    let Some(c) = capturer() else { return };
    let light = Light { direction: Vec3::Z, through: Vec3::new(0.0, 50.0, 0.0), width: 0.05 };
    let cam = Camera { yaw: from(StandardView::Back).yaw + 0.2, ..from(StandardView::Back) };
    let at = pixels_of(c, solid(cylinder(192)), Vec::new(), light, cam);
    for step in -140..=140 {
        let z = f64::from(step) * 0.1;
        // Points close enough to miss no pixel, 20 degrees to either side of the line.
        let across = (-200..=200).map(|k| (f64::from(k) * 0.1).to_radians()).map(|turn| Vec3::new(10.0 * turn.sin(), 10.0 * turn.cos(), z));
        let lit = across.filter(|&p| bright(at(p))).map(|p| cam.to_screen(p, f64::from(SIDE), f64::from(SIDE), RADIUS).unwrap().0 as u32);
        let columns: std::collections::BTreeSet<u32> = lit.collect();
        assert!((1..=2).contains(&columns.len()), "at {z} the line is in the columns {columns:?}");
    }
}

/// The same cylinder with a light along X at y = 50, z = 7: the arc at z = 7, as wide at the sides
/// as in the middle, on the half that faces the light. The flat ends stay plain.
#[test]
fn a_light_line_across_a_cylinder_is_an_arc_on_the_side_of_the_light() {
    let Some(c) = capturer() else { return };
    let light = Light { direction: Vec3::X, through: Vec3::new(0.0, 50.0, 7.0), width: 5.0 };
    let near = pixels_of(c, solid(cylinder(192)), Vec::new(), light, from(StandardView::Back));
    let left = pixels_of(c, solid(cylinder(192)), Vec::new(), light, from(StandardView::Left));
    let top = pixels_of(c, solid(cylinder(192)), Vec::new(), light, from(StandardView::Top));
    for step in -14..=14 {
        let turn = (f64::from(step) * 5.0).to_radians();
        let n = Vec3::new(turn.sin(), turn.cos(), 0.0);
        for (z, want) in [(-7.0, false), (3.9, false), (5.1, true), (7.0, true), (8.9, true), (10.1, false), (14.0, false)] {
            let p = n * 10.0 + Vec3::Z * z;
            assert_eq!(light.meets(p, n), Some(want), "{step} at {z}");
            assert_eq!(bright(near(p)), want, "{} degrees round at {z}", step * 5);
        }
        // Seen from the side the arc runs to where the cylinder turns away from the light.
        let n = Vec3::new(-turn.cos(), turn.sin(), 0.0);
        if step != 0 {
            assert_eq!(bright(left(n * 10.0 + Vec3::Z * 7.0)), step > 0, "{} degrees from the left", step * 5);
        }
        assert!(!bright(top(Vec3::new(9.0 * turn.sin(), 0.0, 15.0))), "the flat end is plain");
    }
    // At the cylinder's left the normal comes along the light and goes on past it. The way to the
    // light changes sides there, which is no line: not at any height off the arc. Several views,
    // as only some pixels straddle the place.
    for turned in 0..8 {
        let side = from(StandardView::Left);
        let at = pixels_of(c, solid(cylinder(192)), Vec::new(), light, Camera { yaw: side.yaw + 0.05 + 0.07 * f64::from(turned), ..side });
        for step in -30..=30 {
            let y = f64::from(step) * 0.05;
            for z in [-14.0, -9.0, -3.0, 2.0, 12.0, 14.0] {
                assert!(!bright(at(Vec3::new(-(100.0 - y * y).sqrt(), y, z))), "a stray line at y {y}, z {z} in view {turned}");
            }
        }
    }
}

/// Where the cylinder ends against the background the picture can take a sample from its inner
/// side, whose far wall does face the light: that is no line on the side turned away. The arc's
/// height looks as any other there.
#[test]
fn a_light_line_leaves_no_speck_on_the_outline_of_the_far_side() {
    let Some(c) = capturer() else { return };
    let light = Light { direction: Vec3::X, through: Vec3::new(0.0, 50.0, 7.0), width: 5.0 };
    for (turned, pitch) in (0..40).flat_map(|turned| [(turned, 0.0), (turned, 0.35)]) {
        let far = from(StandardView::Front);
        let cam = Camera { yaw: far.yaw - 0.4 + 0.02 * f64::from(turned), pitch, ..far };
        // Coarse enough for its corners to show in the outline.
        let at = pixels_of(c, solid(cylinder(48)), Vec::new(), light, cam);
        let right = Vec3::Z.cross(cam.back()).normalized().unwrap();
        // The outline's side that turns away from the light: at the other the arc ends.
        for side in [right, -right].into_iter().filter(|side| side.y < -0.02) {
            for step in 0..60 {
                // From outside the outline inwards.
                let out = side * (10.2 - 0.02 * f64::from(step));
                let (on, off) = (at(out + Vec3::Z * 7.0), at(out + Vec3::Z * 2.0));
                assert!(
                    on.iter().zip(off).all(|(a, b)| a.abs_diff(b) <= 8),
                    "yaw {}, pitch {pitch}, {out:?}: {on:?}, but {off:?} below the arc",
                    cam.yaw
                );
            }
        }
    }
}

/// A flat face square to the light: normal and light run side by side, so the band is the disc
/// round the place where the light goes through it, and a light beside it leaves it plain. Both
/// hold as the view turns, though rounding leaves the normal a hair off the light (#2153).
#[test]
fn a_flat_face_square_to_the_light_holds_still_while_the_view_turns() {
    let Some(c) = capturer() else { return };
    let up = Vec3::new(1.0, -2.0, 3.0).normalized().unwrap();
    let (u, v) = (Vec3::new(2.0, 1.0, 0.0).normalized().unwrap(), Vec3::new(-3.0, 6.0, 5.0).normalized().unwrap());
    let tile = || {
        let corners = [(-15.0, -15.0), (15.0, -15.0), (15.0, 15.0), (-15.0, 15.0)];
        let positions = corners.iter().map(|&(a, b)| u * a + v * b).collect();
        solid(Mesh { positions, normals: vec![up; 4], triangles: vec![[0, 1, 2], [0, 2, 3]], tri_face: vec![0; 2], ..Default::default() })
    };
    assert!(u.cross(v).dot(up) > 0.999, "seen from its outer side");
    let grid = || (-14..=14).flat_map(|a| (-14..=14).map(move |b| (f64::from(a), f64::from(b))));
    let through = Light { direction: up, through: u * 4.0 + v * 3.0 + up * 60.0, width: 12.0 };
    let beside = Light { through: u * 24.0 + v * 9.0 + up * 60.0, ..through };
    for step in 0..12 {
        let cam = Camera { yaw: 0.45 + 0.002 * f64::from(step), pitch: 0.7 + 0.003 * f64::from(step), ..camera() };
        let (disc, plain) = (pixels_of(c, tile(), Vec::new(), through, cam), pixels_of(c, tile(), Vec::new(), beside, cam));
        for (a, b) in grid() {
            let p = u * a + v * b;
            let off = (a - 4.0).hypot(b - 3.0);
            if (off - 6.0).abs() > 0.8 {
                assert_eq!(bright(disc(p)), off < 6.0, "{off} from the light, view {step}");
            }
            assert!(!bright(plain(p)), "the light goes past the face, view {step} at {a}, {b}");
        }
    }
}

/// The same place on a sphere has the same colour from two views, one of them in perspective, and
/// the line is where the definition puts it: a light that neither view looks along or across.
#[test]
fn a_light_line_stays_on_the_model_as_the_view_turns() {
    let Some(c) = capturer() else { return };
    let front = camera();
    let turned = Camera { yaw: front.yaw + 0.5, pitch: front.pitch + 0.3, fov: 0.8, ..front };
    let direction = Vec3::new(2.0, 1.0, 2.0).normalized().unwrap();
    let light = Light { direction, through: Vec3::new(5.0, -45.0, 20.0), width: 18.0 };
    let (first, second) = (pixels_of(c, solid(sphere()), Vec::new(), light, front), pixels_of(c, solid(sphere()), Vec::new(), light, turned));
    let (mut on, mut off) = (0, 0);
    for n in normals().into_iter().filter(|n| [front, turned].iter().all(|cam| n.dot(cam.back()) > 0.6)) {
        let p = n * 15.0;
        let Some(want) = light.meets(p, n) else { continue };
        let (a, b) = (first(p), second(p));
        assert_eq!((bright(a), bright(b)), (want, want), "normal {n:?}");
        assert!(a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 4), "normal {n:?} is {a:?} in one view, {b:?} in the other");
        if want { on += 1 } else { off += 1 }
    }
    assert!(on > 10 && off > 100, "{on} on the line, {off} beside it");
}

/// An open sheet has two outer sides: the one that looks to the light has the line, whichever way
/// the sheet's normals point, and the other has none. A section past the sheet changes neither.
#[test]
fn a_light_line_lies_on_the_side_of_a_sheet_that_looks_to_the_light() {
    let Some(c) = capturer() else { return };
    let sheet = || {
        let corners = [(-15.0, -15.0), (15.0, -15.0), (15.0, 15.0), (-15.0, 15.0)];
        let positions = corners.iter().map(|&(x, z)| Vec3::new(x, 0.0, z)).collect();
        let mesh = Mesh { positions, normals: vec![-Vec3::Y; 4], triangles: vec![[0, 1, 2], [0, 2, 3]], tri_face: vec![0; 2], ..Default::default() };
        vec![SceneMesh::sheet(Arc::new(mesh), Rgb(160, 165, 175))]
    };
    for clip in [Vec::new(), vec![(Vec3::X, 30.0)]] {
        for (y, lit_from) in [(-50.0, StandardView::Front), (50.0, StandardView::Back)] {
            let light = Light { direction: Vec3::Z, through: Vec3::new(3.0, y, 0.0), width: 6.0 };
            for side in [StandardView::Front, StandardView::Back] {
                let at = pixels_of(c, sheet(), clip.clone(), light, from(side));
                for z in [-12.0, 0.0, 12.0] {
                    for (x, on) in [(-10.0, false), (-1.0, false), (1.0, true), (3.0, true), (5.0, true), (7.0, false)] {
                        let shown = bright(at(Vec3::new(x, 0.0, z)));
                        assert_eq!(shown, on && side == lit_from, "light at y {y}, {x} from the {side:?} view, cut {clip:?}");
                    }
                }
            }
        }
    }
}

/// A 30 mm square facing the view, its values -1 at the left, 1 at the right (0 down the
/// middle), coloured from -1 to 1: flat's colour at the left, the middle colour in the middle,
/// tight's at the right.
#[test]
fn values_ramp_through_the_curvature_colours() {
    let Some(c) = capturer() else { return };
    let quad = Mesh {
        positions: vec![Vec3::new(-15.0, 0.0, -15.0), Vec3::new(15.0, 0.0, -15.0), Vec3::new(15.0, 0.0, 15.0), Vec3::new(-15.0, 0.0, 15.0)],
        normals: vec![Vec3::new(0.0, -1.0, 0.0); 4],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        tri_face: vec![0, 0],
        ..Default::default()
    };
    let img = picture(c, quad, Some(vec![-1.0, 1.0, 1.0, -1.0]), AnalysisMode::Values { low: -1.0, high: 1.0 });
    let [flat, middle, tight] = AnalysisColors::DEFAULT.curvature.map(|c| c.map(|v| (v * 255.0).round() as u8));
    let near = |p: [u8; 4], c: [u8; 3]| (0..3).all(|k| (i32::from(p[k]) - i32::from(c[k])).abs() < 60);
    // A tenth of the way in from each side (values -0.8 and 0.8: a tenth of the ramp from its
    // ends), and the middle, where the camera draws them.
    let at = |x: f64| {
        let (px, py) = screen(Vec3::new(x, 0.0, 0.0));
        pixel(&img, px.round() as u32, py.round() as u32)
    };
    let (left, mid, right) = (at(-12.0), at(0.0), at(12.0));
    assert!(near(left, flat), "left {left:?}, flat {flat:?}");
    assert!(near(mid, middle), "middle {mid:?}, {middle:?}");
    assert!(near(right, tight), "right {right:?}, tight {tight:?}");
}

/// Thickness mode (#27198): below `min` clips to black with a light +45° hatch (even when colour
/// vision hatch is off), above `max` clips to shaded white with a dark −45° hatch (only when
/// `clip_low` is set), `focus` leaves in-range faces in the body's own colour, and `NaN` values
/// draw in the body's own colour.
#[test]
fn thickness_clips_out_of_range_with_hatch_and_focus_mode() {
    let Some(c) = capturer() else { return };
    let quad = || Mesh {
        positions: vec![Vec3::new(-15.0, 0.0, -15.0), Vec3::new(15.0, 0.0, -15.0), Vec3::new(15.0, 0.0, 15.0), Vec3::new(-15.0, 0.0, 15.0)],
        normals: vec![Vec3::new(0.0, -1.0, 0.0); 4],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        tri_face: vec![0, 0],
        ..Default::default()
    };
    let sample_patch = |img: &[u8], world_x: f64| -> Vec<[u8; 4]> {
        let (cx, cy) = screen(Vec3::new(world_x, 0.0, 0.0));
        let (cx, cy) = (cx.round() as i32, cy.round() as i32);
        let mut out = Vec::new();
        for dy in -8..=8 {
            for dx in -4..=4 {
                let (x, y) = ((cx + dx).max(0) as u32, (cy + dy).max(0) as u32);
                out.push(pixel(img, x, y));
            }
        }
        out
    };
    let luma = |p: [u8; 4]| (u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2])) / 3;

    // Values across X: left = -5.0 (5 mm, > max=4), middle = -3.0 (3 mm, in-range), right = -1.0 (1 mm, < min=2).
    let vals = vec![-5.0, -1.0, -1.0, -5.0];
    for hatch in [false, true] {
        let colors = AnalysisColors { hatch, ..AnalysisColors::DEFAULT };
        let img = picture_with_colors(
            c,
            quad(),
            Some(vals.clone()),
            AnalysisMode::Thickness { low: -4.0, high: -2.0, clip_low: true, focus: false },
            colors,
        );
        // Right side (< min): black background with always-on light contrast hatch lines.
        let thin = sample_patch(&img, 12.0);
        let thin_min = thin.iter().map(|&p| luma(p)).min().unwrap();
        let thin_max = thin.iter().map(|&p| luma(p)).max().unwrap();
        assert!(
            thin_min < 25 && thin_max > thin_min + 60,
            "hatch={hatch}: thin clip should be black with light hatch, got min={thin_min} max={thin_max}"
        );

        // Left side (> max): shaded white background with always-on dark contrast hatch lines.
        let thick = sample_patch(&img, -12.0);
        let thick_min = thick.iter().map(|&p| luma(p)).min().unwrap();
        let thick_max = thick.iter().map(|&p| luma(p)).max().unwrap();
        assert!(
            thick_max > 190 && thick_max > thick_min + 50,
            "hatch={hatch}: thick clip should be shaded white with dark hatch, got min={thick_min} max={thick_max}"
        );
    }

    // Without `max` (`clip_low: false`): thick side is NOT clipped white; it stays dark blue (blue > red).
    let no_max = picture(c, quad(), Some(vals.clone()), AnalysisMode::Thickness { low: -4.0, high: -2.0, clip_low: false, focus: false });
    let thick_no_max = sample_patch(&no_max, -12.0);
    let avg_r = thick_no_max.iter().map(|p| u32::from(p[0])).sum::<u32>() / thick_no_max.len() as u32;
    let avg_b = thick_no_max.iter().map(|p| u32::from(p[2])).sum::<u32>() / thick_no_max.len() as u32;
    assert!(avg_b > avg_r + 30 && avg_r < 120, "without max, thick side should stay dark blue: avg_r={avg_r} avg_b={avg_b}");

    // Plain un-analysed body colour (and NaN values in Thickness mode).
    let nan_img = picture(c, quad(), Some(vec![f32::NAN; 4]), AnalysisMode::Thickness { low: -4.0, high: -2.0, clip_low: true, focus: false });
    let body_px = sample_patch(&nan_img, 0.0)[0];

    // Focus mode: in-range middle draws in the body's own colour, while `< min` and `> max` remain clipped & hatched.
    let focus_img = picture(c, quad(), Some(vals), AnalysisMode::Thickness { low: -4.0, high: -2.0, clip_low: true, focus: true });
    let focus_mid = sample_patch(&focus_img, 0.0)[0];
    let diff = (0..3).map(|k| (i32::from(focus_mid[k]) - i32::from(body_px[k])).abs()).max().unwrap();
    assert!(diff <= 4, "focus in-range should match body colour: focus={focus_mid:?}, body={body_px:?}");
    let focus_thin = sample_patch(&focus_img, 12.0);
    assert!(focus_thin.iter().map(|&p| luma(p)).min().unwrap() < 25, "focus mode keeps < min clipped black");
    let focus_thick = sample_patch(&focus_img, -12.0);
    assert!(focus_thick.iter().map(|&p| luma(p)).max().unwrap() > 190, "focus mode keeps > max clipped white");
}
