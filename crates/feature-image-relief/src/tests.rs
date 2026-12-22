use super::*;
use cad_geom::det;
use solidcraft_kernel::query::Query;
use solidcraft_kernel::{BoolOp, boolean, box_solid, cylinder};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn flat(width: usize, height: usize, level: f32) -> Grey {
    Grey::new(width, height, vec![level; width * height]).unwrap()
}

/// [`relief`], its steps as [`raise_with`] and [`lay_with`] take them.
fn relief_with(body: &Body, image: &Grey, r: &Relief, align: bool, finer: f64, thin: bool) -> Result<ReliefMesh, ReliefError> {
    raise_with(&lay_with(body, image, r, finer)?, r, align, thin)
}

/// The face a point lies on.
fn face_at(body: &Body, p: Vec3) -> usize {
    let q = Query::new(body.record());
    q.faces_at(p, 1e-6).first().map(|f| f.1).unwrap()
}

fn volume(m: &ReliefMesh) -> f64 {
    let p = |i: u32| m.positions[i as usize];
    m.triangles.iter().map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0).sum()
}

/// Every side run by exactly two triangles, once each way.
fn closed(m: &ReliefMesh) -> bool {
    let mut sides = std::collections::HashMap::new();
    for t in &m.triangles {
        for k in 0..3 {
            *sides.entry((t[k], t[(k + 1) % 3])).or_insert(0u32) += 1;
        }
    }
    sides.iter().all(|(&(a, b), &n)| n == 1 && sides.get(&(b, a)) == Some(&1))
}

/// The height of the mesh's highest triangle over `(x, y)`.
fn top_at(m: &ReliefMesh, x: f64, y: f64) -> f64 {
    let mut top = f64::MIN;
    for t in &m.triangles {
        let [a, b, c] = t.map(|i| m.positions[i as usize]);
        let side = |p: Vec3, q: Vec3| (q.x - p.x) * (y - p.y) - (q.y - p.y) * (x - p.x);
        let n = (b - a).cross(c - a);
        if n.z > 0.0 && side(a, b) >= -1e-12 && side(b, c) >= -1e-12 && side(c, a) >= -1e-12 {
            top = top.max(a.z - (n.x * (x - a.x) + n.y * (y - a.y)) / n.z);
        }
    }
    top
}

fn top_relief() -> Relief {
    Relief {
        face: 0,
        anchor: v(10.0, 10.0, 10.0),
        facing: None,
        width: 30.0,
        angle: 0.0,
        height: 1.0,
        base: 0.0,
        tones: Tones::default(),
        engrave: false,
        invert: false,
        mapping: Mapping::Wrap,
        tile: false,
        resolution: 0.5,
        max_triangles: DEFAULT_MAX_TRIANGLES,
    }
}

/// The widest the wall at a solid's border can be where the relief climbs at least twice the
/// `resolution` there: the side asked at the border is half of it, 0.25 mm longer for each
/// millimetre in ([`GRADE`]), and a side is at most 1.5 times the side asked at its middle. One that
/// reaches w in has its middle w / 2 in, so w = 1.5 (resolution / 2 + GRADE w / 2) at most.
fn wall_at_most(resolution: f64) -> f64 {
    0.75 * resolution / (1.0 - 0.75 * GRADE)
}

/// A white image wider than the top of a 20 × 20 × 10 box covers all of it: every point inside the
/// top rises 1 mm, the border stays. The volume added is the top's 400 mm² × 1 mm less the wedge
/// over the border row of triangles, half its width × 1 mm along the 80 mm border ([`wall_at_most`]).
/// The mesh stays closed and the top is at 11 mm.
#[test]
fn a_white_image_over_a_whole_flat_face_raises_it_by_the_height() {
    let body = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 10.0)).unwrap();
    let image = flat(30, 30, 1.0);
    let r = Relief { face: face_at(&body, v(10.0, 10.0, 10.0)), ..top_relief() };
    let started = std::time::Instant::now();
    let m = relief(&body, &image, &r).unwrap();
    println!("{} triangles in {:?}", m.triangles.len(), started.elapsed());
    assert!(closed(&m));
    let added = volume(&m) - 4000.0;
    let border = wall_at_most(r.resolution);
    assert!((400.0 - 80.0 * border / 2.0..=400.0).contains(&added), "{added}");
    let top = m.positions.iter().map(|p| p.z).fold(f64::MIN, f64::max);
    assert!((top - 11.0).abs() < 1e-9, "{top}");

    // Sunk rather than raised: the same points move the same distance the other way, and a
    // prism's volume is linear in its heights, so exactly as much is taken away before points are
    // thinned. Thinned, each surface lies within a twentieth of the resolution of that: over the
    // wall (80 mm by at most 1 mm and its width) it holds at most so much more or less.
    let sunk = Relief { engrave: true, ..r };
    let whole = |r: &Relief| volume(&relief_with(&body, &image, r, false, FINER, false).unwrap()) - 4000.0;
    assert!((whole(&r) + whole(&sunk)).abs() < 1e-6, "{} {}", whole(&r), whole(&sunk));
    let taken = 4000.0 - volume(&relief(&body, &image, &sunk).unwrap());
    assert!((taken - added).abs() < 2.0 * 80.0 * (1.0 + border) * 0.05 * r.resolution, "{taken} {added}");
    // Inverted, white is low: nothing moves.
    let none = relief(&body, &image, &Relief { invert: true, ..r }).unwrap();
    assert_eq!(none.moved, 0);
}

/// A black image moves nothing; the body's volume is kept to rounding.
#[test]
fn a_black_image_changes_nothing() {
    let body = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 10.0)).unwrap();
    let image = flat(30, 30, 0.0);
    let r = Relief { face: face_at(&body, v(10.0, 10.0, 10.0)), ..top_relief() };
    let m = relief(&body, &image, &r).unwrap();
    assert_eq!(m.moved, 0);
    assert!(closed(&m));
    assert!((volume(&m) - 4000.0).abs() < 1e-6);
    // Inverted, black is high: the whole top rises as the white image's does.
    let up = relief(&body, &image, &Relief { invert: true, ..r }).unwrap();
    assert!(up.moved > 0);
    let top = up.positions.iter().map(|p| p.z).fold(f64::MIN, f64::max);
    assert!((top - 11.0).abs() < 1e-9, "{top}");
}

/// The angle (round the axis) over which points rose, on a cylinder about z through the origin.
fn raised_angles(m: &ReliefMesh, radius: f64) -> (f64, f64) {
    let mut lo = f64::MAX;
    let mut hi = f64::MIN;
    for p in &m.positions {
        let r = (p.x * p.x + p.y * p.y).sqrt();
        if r > radius + 1e-6 {
            let a = p.y.det_atan2(p.x);
            lo = lo.min(a);
            hi = hi.max(a);
        }
    }
    (lo, hi)
}

/// On a cylinder of radius 10, a white image 16 mm wide wrapped round it covers 16 mm of arc:
/// 1.6 radians, centred on the anchor. Projected along the anchor's normal it covers the points
/// within 8 mm of the axis plane across: 2 asin(0.8) = 1.8546 radians. The edges are found within
/// one triangle side (at most 1.5 × 0.25 mm, 0.0375 radians at radius 10) inside them, and the
/// image's level fades to dark over the half pixel past its edge (its pixels are 1 mm, unsmoothed
/// for triangles shorter than they are), so points rise up to 0.5 mm past it: 0.05 radians
/// wrapped, out to 8.5 mm across (asin 0.85) projected.
#[test]
fn a_wrapped_image_keeps_its_width_round_a_cylinder_and_a_projected_one_does_not() {
    let body = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 10.0, 20.0).unwrap();
    let anchor = v(-10.0, 0.0, 10.0);
    let face = face_at(&body, anchor);
    let image = flat(16, 16, 1.0);
    let r = Relief {
        face,
        anchor,
        facing: None,
        width: 16.0,
        angle: 0.0,
        height: 0.5,
        base: 0.0,
        tones: Tones::default(),
        engrave: false,
        invert: false,
        mapping: Mapping::Wrap,
        tile: false,
        resolution: 0.25,
        max_triangles: DEFAULT_MAX_TRIANGLES,
    };
    let started = std::time::Instant::now();
    let wrapped = relief(&body, &image, &r).unwrap();
    println!("{} triangles in {:?}", wrapped.triangles.len(), started.elapsed());
    assert!(closed(&wrapped));
    // Angles about the anchor at π: measure them from the far side.
    let turn = |m: &ReliefMesh| {
        let rotated = ReliefMesh { positions: m.positions.iter().map(|p| v(-p.x, -p.y, p.z)).collect(), ..m.clone() };
        raised_angles(&rotated, 10.0)
    };
    let (lo, hi) = turn(&wrapped);
    assert!((-0.85..=-0.8 + 0.0375).contains(&lo), "{lo}");
    assert!((0.8 - 0.0375..=0.85).contains(&hi), "{hi}");
    let projected = relief(&body, &image, &Relief { mapping: Mapping::Project, ..r }).unwrap();
    assert!(closed(&projected));
    let (half, past) = (0.8f64.det_asin(), 0.85f64.det_asin());
    let (lo, hi) = turn(&projected);
    assert!((-past..=-half + 0.0375).contains(&lo), "{lo}");
    assert!((half - 0.0375..=past).contains(&hi), "{hi}");
}

/// A bore of radius 3 through a block: its face is concave seen from the material's outside, so
/// raising it moves points toward the axis, and a relief taller than the radius would cross
/// itself. It is refused, and the height it names fits.
#[test]
fn a_relief_taller_than_a_bore_is_refused_with_the_height_that_fits() {
    let block = box_solid(v(-10.0, -10.0, 0.0), v(10.0, 10.0, 20.0)).unwrap();
    let bore = cylinder(v(0.0, 0.0, -1.0), v(0.0, 0.0, 1.0), 3.0, 22.0).unwrap();
    let body = boolean(&block, &bore, BoolOp::Cut).unwrap().unwrap();
    let anchor = v(3.0, 0.0, 10.0);
    let face = face_at(&body, anchor);
    let image = flat(10, 10, 1.0);
    let r = Relief {
        face,
        anchor,
        facing: None,
        width: 10.0,
        angle: 0.0,
        height: 5.0,
        base: 0.0,
        tones: Tones::default(),
        engrave: false,
        invert: false,
        mapping: Mapping::Wrap,
        tile: false,
        resolution: 0.5,
        max_triangles: DEFAULT_MAX_TRIANGLES,
    };
    let Err(ReliefError::Folds { max_height, .. }) = relief(&body, &image, &r) else {
        panic!("a relief taller than the bore is refused");
    };
    assert!(max_height > 0.0 && max_height < 3.0, "{max_height}");
    let fits = relief(&body, &image, &Relief { height: max_height, ..r }).unwrap();
    assert!(closed(&fits));
}

/// An image `n` pixels square whose levels jump from pixel to pixel.
fn jumps(n: usize) -> Grey {
    Grey::new(n, n, (0..n * n).map(|i| ((i % n * 7 + i / n * 11) % 5) as f32 / 4.0).collect()).unwrap()
}

/// One triangle more than allowed is refused with the count, as many as allowed is not; many times
/// more than allowed, before they are thinned and counted. The image's levels jump from pixel to
/// pixel, so thinning takes out few of its triangles.
#[test]
fn too_many_triangles_are_refused() {
    let body = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 10.0)).unwrap();
    let image = jumps(60);
    let r = Relief { face: face_at(&body, v(10.0, 10.0, 10.0)), ..top_relief() };
    let made = relief(&body, &image, &r).unwrap();
    let count = made.triangles.len();
    assert_eq!(relief(&body, &image, &Relief { max_triangles: count, ..r }), Ok(made));
    assert_eq!(relief(&body, &image, &Relief { max_triangles: count - 1, ..r }), Err(ReliefError::TooManyTriangles { count, cap: count - 1 }));
    assert_eq!(relief(&body, &image, &Relief { max_triangles: count / 10, ..r }), Err(ReliefError::TooFine));
}

/// A resolution finer than the image's pixels, 1 mm here, is as asked while its triangles fit. Where
/// they do not, the relief is the one a resolution of a pixel gives, on a solid and on a mesh body.
/// One of a pixel that does not fit is refused.
#[test]
fn a_resolution_too_fine_for_the_image_falls_back_to_its_pixels() {
    let solid = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 10.0)).unwrap();
    let image = jumps(30);
    for body in [solid.clone(), as_mesh(&solid)] {
        let face = if body.is_mesh() { 0 } else { face_at(&body, v(10.0, 10.0, 10.0)) };
        let facing = body.is_mesh().then_some(v(0.0, 0.0, 1.0));
        let at_pixels = Relief { face, facing, resolution: 1.0, ..top_relief() };
        let pixels = relief(&body, &image, &at_pixels).unwrap();
        let most = pixels.triangles.len();
        let finer = Relief { resolution: 0.25, ..at_pixels };
        assert!(relief(&body, &image, &finer).unwrap().triangles.len() > 2 * most, "as asked while it fits");
        let capped = Relief { resolution: 0.1, max_triangles: most, ..at_pixels };
        assert_eq!(relief(&body, &image, &capped), Ok(pixels));
        let refused = relief(&body, &image, &Relief { max_triangles: most / 20, ..capped });
        assert_eq!(refused, Err(ReliefError::TooFine));
    }
}

/// Numbers out of range and a centre off the face are refused, never meshed.
#[test]
fn bad_numbers_are_refused() {
    let body = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 10.0)).unwrap();
    let image = flat(4, 4, 1.0);
    let r = Relief { face: face_at(&body, v(10.0, 10.0, 10.0)), ..top_relief() };
    for bad in [Relief { width: 0.0, ..r }, Relief { height: f64::NAN, ..r }, Relief { resolution: -1.0, ..r }, Relief { face: 99, ..r }] {
        assert!(matches!(relief(&body, &image, &bad), Err(ReliefError::Input(_))), "{bad:?}");
    }
    assert!(relief(&body, &image, &Relief { anchor: v(10.0, 10.0, 500.0), ..r }).is_err());
}

/// A PNG's grey: the luma times the alpha, so a transparent pixel is dark.
#[test]
fn an_image_reads_as_luma_times_alpha() {
    let mut png = Vec::new();
    let pixels = image::RgbaImage::from_raw(2, 1, vec![255, 255, 255, 255, 255, 255, 255, 0]).unwrap();
    pixels.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let g = Grey::decode(&png).unwrap();
    assert_eq!((g.width(), g.height()), (2, 1));
    assert!((g.at(0.5, 0.5) - 1.0).abs() < 1e-6);
    assert!(g.at(1.5, 0.5).abs() < 1e-6);
    assert!(matches!(Grey::decode(b"not an image"), Err(ReliefError::Image(_))));
}

/// The distance to the nearest slope: a light square in a dark image has its slope at its edge
/// pixels, and a pixel three in from them is three away.
#[test]
fn detail_distance_measures_from_the_slopes() {
    let mut values = vec![0.0f32; 20 * 20];
    for y in 5..15 {
        for x in 5..15 {
            values[y * 20 + x] = 1.0;
        }
    }
    let g = Grey::new(20, 20, values).unwrap();
    let d = g.detail_distance(None).unwrap();
    assert_eq!(d[5 * 20 + 5], 0.0);
    assert_eq!(d[8 * 20 + 10], 3.0);
    assert!(flat(5, 5, 0.0).detail_distance(None).is_none());
    // A light image's edge is a slope (dark past it).
    assert_eq!(flat(5, 5, 1.0).detail_distance(None).unwrap()[0], 0.0);
}

/// Smoothed for triangles 8 pixels long, an image whose left half is light averages squares of 4
/// pixels and softens them: away from its edges the light half stays light (dark past the image's
/// own edge softens that edge too), and the step becomes a
/// slope over a triangle or more each way (two or more of the new pixels), falling from left to
/// right. An image whose pixels are longer than a triangle is kept as it is.
#[test]
fn smoothing_turns_a_step_sharper_than_a_triangle_into_a_slope() {
    let values: Vec<f32> = (0..40 * 40).map(|i| if i % 40 < 20 { 1.0 } else { 0.0 }).collect();
    let g = Grey::new(40, 40, values).unwrap();
    let Smoothed { image: s, step, margin, cover } = g.smoothed(8.0, false);
    // Softened twice, so the edge fades into two pixels more on each side.
    assert_eq!((s.width(), s.height(), step, margin), (14, 14, [4.0, 4.0], 2));
    let row: Vec<f64> = (0..10).map(|x| s.at(x as f64 + 2.5, 7.5)).collect();
    assert!((row[2] - 1.0).abs() < 1e-6, "{row:?}");
    assert!(row.windows(2).skip(2).all(|p| p[0] >= p[1] - 1e-9), "falls from left to right: {row:?}");
    let between = row.iter().filter(|&&v| v > 0.05 && v < 0.95).count();
    assert!(between >= 4, "a slope over two pixels or more each way: {row:?}");
    // The image's own edge is the same slope the other way, about the edge: half light on it. So
    // is the share of each column the image covers.
    let edge: Vec<f64> = (0..4).map(|x| s.at(x as f64 + 0.5, 7.5)).collect();
    for (k, v) in edge.iter().enumerate() {
        assert!((v - (1.0 - edge[3 - k])).abs() < 1e-6, "{edge:?}");
        assert!((v - cover[0][k]).abs() < 1e-6, "{edge:?} {:?}", cover[0]);
    }
    assert!((s.at(2.0, 7.5) - 0.5).abs() < 1e-6);
    let kept = g.smoothed(0.8, false);
    assert!(matches!(kept.image, std::borrow::Cow::Borrowed(_)) && (kept.step, kept.margin) == ([1.0, 1.0], 0));
    assert_eq!(g.smoothed(f64::NAN, false).step, [1.0, 1.0]);
}

/// A sphere has no flat that keeps lengths: Wrap lays its parameters out scaled at the centre,
/// so the image stands where the centre is, at the height asked, and the mesh stays closed.
/// Near the centre (a pole of no parameter is near it on the equator) lengths are kept to first
/// order: the raised points lie within the image's half-diagonal (8 √2 mm of arc) of the centre.
#[test]
fn a_wrapped_image_on_a_sphere_stands_round_its_centre() {
    let body = solidcraft_kernel::sphere(v(0.0, 0.0, 0.0), 10.0).unwrap();
    let anchor = v(-10.0, 0.0, 0.0);
    let image = flat(16, 16, 1.0);
    let r = Relief {
        face: face_at(&body, anchor),
        anchor,
        facing: None,
        width: 16.0,
        angle: 0.3,
        height: 0.5,
        base: 0.0,
        tones: Tones::default(),
        engrave: false,
        invert: false,
        mapping: Mapping::Wrap,
        tile: false,
        resolution: 0.5,
        max_triangles: DEFAULT_MAX_TRIANGLES,
    };
    let m = relief(&body, &image, &r).unwrap();
    assert!(closed(&m));
    let mut highest = 0.0f64;
    for p in &m.positions {
        let radius = (p.x * p.x + p.y * p.y + p.z * p.z).sqrt();
        highest = highest.max(radius);
        if radius > 10.0 + 1e-6 {
            let arc = 10.0 * (-p.x / radius).clamp(-1.0, 1.0).det_acos();
            assert!(arc <= 8.0 * 2f64.sqrt() * 1.05, "a raised point {arc} mm of arc from the centre");
        }
    }
    assert!((highest - 10.5).abs() < 1e-9, "{highest}");
}

/// The image's fine triangles stay on the picked face: a plate's bottom, right under an image on
/// its top, keeps about the plate's own triangles (28 with no image; a hundred or so as its
/// edges take the sides' nodes), where taking the image's 0.5 mm would be thousands; the sides
/// are fine only along the top edge. The top takes what the image's one step asks: along its
/// 34 mm, sides of 0.5 mm growing by 0.25 mm a millimetre away on both sides, which is
/// 34 × 2 / (0.433 × 0.25 × 0.5) ≈ 1260 equilateral triangles; sides up to 1.5 times as long
/// before they are split cover up to 2.25 times the area, so at least 1260 / 2.25 (as meshed,
/// before the points its shape does not need are taken out).
#[test]
fn the_fine_triangles_stay_on_the_picked_face() {
    let body = box_solid(v(0.0, 0.0, 0.0), v(60.0, 40.0, 8.0)).unwrap();
    let (w, h) = (64, 64);
    let image = Grey::new(w, h, (0..w * h).map(|i| if i % w < w / 2 { 1.0 } else { 0.0 }).collect()).unwrap();
    let r = Relief { face: face_at(&body, v(30.0, 20.0, 8.0)), anchor: v(30.0, 20.0, 8.0), width: 34.0, resolution: 0.5, ..top_relief() };
    let m = relief_with(&body, &image, &r, true, FINER, false).unwrap();
    let centre_z = |t: &[u32; 3]| t.iter().map(|&i| m.positions[i as usize].z).sum::<f64>() / 3.0;
    let bottom = m.triangles.iter().filter(|t| centre_z(t) < 1e-9).count();
    let sides = m.triangles.iter().filter(|t| (1e-9..8.0 - 1e-9).contains(&centre_z(t))).count();
    let top = m.triangles.len() - bottom - sides;
    assert!(bottom <= 200, "{bottom} triangles on the bottom");
    assert!(sides <= 1000, "{sides} triangles on the sides");
    let asked = 34.0 * 2.0 / (3f64.sqrt() / 4.0 * GRADE * r.resolution);
    assert!(top as f64 >= asked / 2.25, "{top} on top, {asked} asked");
}

/// A disc 2 mm high, its wall steep: the wall's triangles come out finer than with the size the
/// resolution asks (0.29 mm against 0.45 mm across the plate, on average), and its sides are
/// turned along it, so at least a tenth fewer pairs meet at more than 15° than with the sides as
/// they were meshed (about a fifth fewer here). Closed either way, with about the same volume.
#[test]
fn a_steep_wall_takes_finer_triangles_turned_along_it() {
    let body = box_solid(v(0.0, 0.0, 0.0), v(40.0, 40.0, 8.0)).unwrap();
    let n = 64;
    let image =
        Grey::new(n, n, (0..n * n).map(|k| if ((k % n) as f64 - 31.5).det_hypot((k / n) as f64 - 31.5) < 20.0 { 1.0 } else { 0.0 }).collect())
            .unwrap();
    let r =
        Relief { face: face_at(&body, v(20.0, 20.0, 8.0)), anchor: v(20.0, 20.0, 8.0), width: 32.0, height: 2.0, resolution: 0.5, ..top_relief() };
    let (turned, kept) = (relief_with(&body, &image, &r, true, FINER, false).unwrap(), relief_with(&body, &image, &r, false, FINER, false).unwrap());
    let sharp = |m: &ReliefMesh, deg: f64| {
        let p = |i: u32| m.positions[i as usize];
        let normal = |t: &[u32; 3]| {
            let c = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
            c * (1.0 / c.len())
        };
        let mut pairs = std::collections::HashMap::new();
        for (k, t) in m.triangles.iter().enumerate() {
            for s in 0..3 {
                let (a, b) = (t[s], t[(s + 1) % 3]);
                pairs.entry((a.min(b), a.max(b))).or_insert_with(Vec::new).push(k);
            }
        }
        // Sharper than the angle and above the plate (its own box edges are not counted).
        pairs
            .iter()
            .filter(|((a, b), ts)| p(*a).z > 8.0 + 1e-9 && p(*b).z > 8.0 + 1e-9 && ts.len() == 2)
            .filter(|(_, ts)| normal(&m.triangles[ts[0]]).dot(normal(&m.triangles[ts[1]])) < deg.to_radians().det_cos())
            .count()
    };
    let (sharp_turned, sharp_kept) = (sharp(&turned, 15.0), sharp(&kept, 15.0));
    assert!(closed(&turned) && closed(&kept));
    // Turning a diagonal of a pair not in one plane moves the surface a little: well within 1 %
    // of the volume the disc adds (π × 10² mm² × 2 mm, less its sloped rim).
    let added = volume(&kept) - 40.0 * 40.0 * 8.0;
    assert!(added > 500.0 && added < 640.0, "{added}");
    assert!((volume(&turned) - volume(&kept)).abs() < 0.01 * added, "{} {}", volume(&turned), volume(&kept));
    assert!(sharp_turned * 10 < sharp_kept * 9, "{sharp_turned} sharp pairs turned, {sharp_kept} as meshed");
    // The wall: triangles steeper than 45°, their sides measured across the plate.
    let wall = |m: &ReliefMesh| {
        let p = |i: u32| m.positions[i as usize];
        let sides: Vec<f64> = m
            .triangles
            .iter()
            .filter(|t| t.iter().all(|&i| p(i).z > 8.0 - 1e-9) && t.iter().any(|&i| p(i).z > 8.0 + 1e-9))
            .filter(|t| {
                let c = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
                c.z.abs() < 45f64.to_radians().det_cos() * c.len()
            })
            .flat_map(|t| (0..3).map(move |k| (t[k], t[(k + 1) % 3])))
            .map(|(a, b)| (p(a).x - p(b).x).det_hypot(p(a).y - p(b).y))
            .collect();
        (sides.len(), sides.iter().sum::<f64>() / sides.len().max(1) as f64, sides.iter().copied().fold(0.0, f64::max))
    };
    // As fine as the resolution, the wall's sides run about half a millimetre; at most `FINER`
    // times finer, the steeper part of the wall asks less, and the sides shrink on average.
    let coarse = relief_with(&body, &image, &r, true, 1.0, false).unwrap();
    let ((n_fine, fine, _), (n_coarse, plain, _)) = (wall(&turned), wall(&coarse));
    assert!(n_fine > n_coarse && fine < 0.75 * plain, "{fine} mm against {plain} mm");
}

/// An image on the flat top of a plate with holes: only the top follows the relief's tolerance
/// (a twentieth of the resolution). The holes' walls and the bottom take a standard export's
/// (2e-4 of the body's size, 0.028 mm here): about as many triangles as such an export gives them
/// (a few more where a hole's rim, shared with the top, takes the image's finer sides), not the
/// several times more the relief's 0.005 mm asks of the holes.
#[test]
fn the_other_faces_are_meshed_as_an_export_meshes_them() {
    let mut body = box_solid(v(0.0, 0.0, 0.0), v(100.0, 100.0, 10.0)).unwrap();
    for i in 0..3 {
        for j in 0..3 {
            let hole = cylinder(v(20.0 + 30.0 * i as f64, 20.0 + 30.0 * j as f64, -1.0), v(0.0, 0.0, 1.0), 3.0, 12.0).unwrap();
            body = boolean(&body, &hole, BoolOp::Cut).unwrap().unwrap();
        }
    }
    let at = v(35.0, 35.0, 10.0);
    let n = 32;
    let image =
        Grey::new(n, n, (0..n * n).map(|k| if ((k % n) as f64 - 15.5).det_hypot((k / n) as f64 - 15.5) < 10.0 { 1.0 } else { 0.0 }).collect())
            .unwrap();
    let r = Relief { face: face_at(&body, at), anchor: at, width: 20.0, resolution: 0.1, ..top_relief() };
    let m = relief(&body, &image, &r).unwrap();
    assert!(closed(&m));
    let below =
        |positions: &[Vec3], triangles: &[[u32; 3]]| triangles.iter().filter(|t| t.iter().all(|&i| positions[i as usize].z < 10.0 - 1e-9)).count();
    let spec = |chord: f64| MeshSpec { chord, size: None, min_angle: MESH_MIN_ANGLE };
    let export = body.welded_mesh(&spec(body.size() * 2e-4), None).unwrap().0;
    let fine = body.welded_mesh(&spec(0.005), None).unwrap().0;
    let (ours, theirs, finest) =
        (below(&m.positions, &m.triangles), below(&export.positions, &export.triangles), below(&fine.positions, &fine.triangles));
    assert!(ours * 20 <= theirs * 21 && 2 * ours < finest, "{ours} below the top, against {theirs} exported and {finest} at the relief's tolerance");
}

/// On a plane the image point comes from an affine map worked out once: the same, to rounding,
/// as through the surface, for the image wrapped and projected, turned, off the plane by less
/// than the reach (none farther), and on a plane slanted to every axis.
#[test]
fn a_plane_maps_into_the_image_as_through_its_surface() {
    // A turn by 0.7 rad about (1, 2, 3) / |(1, 2, 3)| (Rodrigues).
    let (c, s) = (0.7f64.det_cos(), 0.7f64.det_sin());
    let k = 14f64.sqrt();
    let (x, y, z) = (1.0 / k, 2.0 / k, 3.0 / k);
    let r = [
        [c + x * x * (1.0 - c), x * y * (1.0 - c) - z * s, x * z * (1.0 - c) + y * s],
        [y * x * (1.0 - c) + z * s, c + y * y * (1.0 - c), y * z * (1.0 - c) - x * s],
        [z * x * (1.0 - c) - y * s, z * y * (1.0 - c) + x * s, c + z * z * (1.0 - c)],
    ];
    let turn = |p: Vec3| {
        v(r[0][0] * p.x + r[0][1] * p.y + r[0][2] * p.z, r[1][0] * p.x + r[1][1] * p.y + r[1][2] * p.z, r[2][0] * p.x + r[2][1] * p.y + r[2][2] * p.z)
    };
    // Column-major, as `transform_matrix` takes it.
    let m = [[r[0][0], r[1][0], r[2][0], 0.0], [r[0][1], r[1][1], r[2][1], 0.0], [r[0][2], r[1][2], r[2][2], 0.0], [0.0, 0.0, 0.0, 1.0]];
    let block = box_solid(v(0.0, 0.0, 0.0), v(40.0, 30.0, 10.0)).unwrap();
    let tilted = solidcraft_kernel::transform_matrix(&block, m).unwrap();
    let same = |p: Vec3| p;
    for (body, move_by) in [(&block, &same as &dyn Fn(Vec3) -> Vec3), (&tilted, &turn)] {
        let centre = move_by(v(20.0, 15.0, 10.0));
        let (e1, e2, normal) = (move_by(v(1.0, 0.0, 0.0)), move_by(v(0.0, 1.0, 0.0)), move_by(v(0.0, 0.0, 1.0)));
        let face = face_at(body, centre);
        for mapping in [Mapping::Wrap, Mapping::Project] {
            let map = map::FaceMap::new(body, face, centre, 0.4, mapping).unwrap();
            assert!(map.is_affine());
            for (k, (a, b, off)) in [(3.0, -2.0, 0.0), (-5.0, 4.0, 0.2), (1.0, 1.0, -0.4), (0.0, 0.0, 0.9), (2.0, 2.0, 2.0)].into_iter().enumerate() {
                let p = centre + e1 * a + e2 * b + normal * off;
                let (fast, slow) = (map.image_xy_within(p, 1.0), map.image_xy_on_surface(p, 1.0));
                match (fast, slow) {
                    (Some(f), Some(s)) => assert!((f[0] - s[0]).det_hypot(f[1] - s[1]) < 1e-9, "{k}: {f:?} against {s:?}"),
                    (f, s) => assert_eq!(f.is_some(), s.is_some(), "{k}"),
                }
                assert_eq!(fast.is_some(), off.abs() <= 1.0, "{k}");
            }
        }
    }
}

/// A stripe of light two pixels wide at the left of an image 20 wide. Alone, the pixel at the
/// right edge is 17 pixels from the stripe's slope (dark past the edge, so the stripe's left
/// side is a slope too, at pixel 0 — but that is 19 away going left). Tiled, the image starts
/// again past the right edge: that pixel's neighbour is the next tile's stripe, so it is on a
/// slope itself. The tiled image reads the same a tile along, smoothed or not.
#[test]
fn a_tiled_image_runs_on_round_its_edges() {
    let values: Vec<f32> = (0..20 * 10).map(|i| if i % 20 < 2 { 1.0 } else { 0.0 }).collect();
    let g = Grey::new(20, 10, values).unwrap();
    let alone = g.detail_distance(None).unwrap();
    assert!(alone[5 * 20 + 19] >= 16.0, "{}", alone[5 * 20 + 19]);
    let Smoothed { image: tiled, step: scale, .. } = g.smoothed(0.5, true);
    assert!(tiled.is_tiled() && scale == [1.0, 1.0]);
    assert_eq!(tiled.detail_distance(None).unwrap()[5 * 20 + 19], 0.0);
    for x in [0.3, 1.0, 7.7, 19.9] {
        assert!((tiled.at(x, 4.2) - tiled.at(x + 20.0, 4.2 - 10.0)).abs() < 1e-12, "{x}");
    }
    // Smoothed for triangles 6 pixels long: squares of 3, a whole number each way (20 / 3 rounds
    // to 7, so each is 20 / 7 pixels across and 10 / 3 down), and still a tile along.
    let Smoothed { image: smooth, step: scale, .. } = g.smoothed(6.0, true);
    assert_eq!((smooth.width(), smooth.height()), (7, 3));
    assert!((scale[0] - 20.0 / 7.0).abs() < 1e-12 && (scale[1] - 10.0 / 3.0).abs() < 1e-12, "{scale:?}");
    assert!((smooth.at(0.2, 1.0) - smooth.at(7.2, 1.0)).abs() < 1e-12);
    // The stripe's light, smoothed round the edge, reaches both sides of it.
    assert!(smooth.at(0.5, 1.5) > 0.05 && smooth.at(6.5, 1.5) > 0.05, "{} {}", smooth.at(0.5, 1.5), smooth.at(6.5, 1.5));
}

/// A light disc 2 mm across in an image 5 mm wide, tiled on the 20 × 20 top of a box from its
/// centre: the discs sit every 5 mm, at 0, 5, 10, 15 and 20 mm each way, so the top holds 3 × 3
/// whole discs, 12 halves on its sides and 4 quarters at its corners: 16 discs' worth, where the
/// image alone raises one. Each disc is meshed alike, so 16 times the points rise, give or take
/// what the border takes from the cut discs (their points on it stay): between 8 and 24 times.
#[test]
fn a_tiled_image_repeats_over_the_whole_face() {
    let body = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 10.0)).unwrap();
    let values: Vec<f32> = (0..50 * 50).map(|i| if ((i % 50) as f64 - 24.5).det_hypot((i / 50) as f64 - 24.5) < 10.0 { 1.0 } else { 0.0 }).collect();
    let image = Grey::new(50, 50, values).unwrap();
    let r = Relief { face: face_at(&body, v(10.0, 10.0, 10.0)), width: 5.0, resolution: 0.25, ..top_relief() };
    let one = relief(&body, &image, &r).unwrap();
    let started = std::time::Instant::now();
    let tiled = relief(&body, &image, &Relief { tile: true, ..r }).unwrap();
    println!("{} triangles in {:?}; one image {}", tiled.triangles.len(), started.elapsed(), one.triangles.len());
    assert!(closed(&tiled));
    let ratio = tiled.moved as f64 / one.moved as f64;
    assert!((8.0..=24.0).contains(&ratio), "{} / {} = {ratio}", tiled.moved, one.moved);
    // A disc rises at each tile's centre and nowhere between them.
    let risen = |x: f64, y: f64| top_at(&tiled, x, y) > 10.5;
    assert!(risen(5.0, 15.0) && risen(15.0, 5.0) && !risen(7.5, 7.5));
}

/// A whole cylinder of radius 10 goes round in 20π mm; a tile 15 mm wide wrapped along it
/// (angle 0) would leave a seam, so 4 tiles go round (20π / 15 = 4.19 rounds to 4), each 5π mm.
/// Turned a quarter, the image's height runs round instead. Half the cylinder (a face cut short
/// of a turn) has no turn to fit, and neither has a plane.
#[test]
fn tiles_round_a_whole_cylinder_fit_a_whole_number_of_times() {
    let body = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 10.0, 20.0).unwrap();
    let anchor = v(-10.0, 0.0, 10.0);
    let face = face_at(&body, anchor);
    let turn = map::FaceMap::new(&body, face, anchor, 0.0, Mapping::Wrap).unwrap().turn().unwrap();
    let round = std::f64::consts::TAU * 10.0;
    assert!((turn[0].det_hypot(turn[1]) - round).abs() < 1e-9 && turn[1].abs() < 1e-9, "{turn:?}");
    let fit = image_map::tiles_round(Some(turn), 15.0, 7.5);
    assert!((15.0 * fit - round / 4.0).abs() < 1e-9, "{fit}");
    let quarter = map::FaceMap::new(&body, face, anchor, std::f64::consts::FRAC_PI_2, Mapping::Wrap).unwrap().turn().unwrap();
    assert!((image_map::tiles_round(Some(quarter), 15.0, 7.5) * 7.5 - round / 8.0).abs() < 1e-9);
    assert_eq!(image_map::tiles_round(Some([3.0, 4.0]), 15.0, 7.5), 1.0, "aslant: no fit");
    assert!(map::FaceMap::new(&body, face, anchor, 0.0, Mapping::Project).unwrap().turn().is_none());

    let half = boolean(&body, &box_solid(v(0.0, -20.0, -1.0), v(20.0, 20.0, 21.0)).unwrap(), BoolOp::Cut).unwrap().unwrap();
    let face = face_at(&half, anchor);
    assert!(map::FaceMap::new(&half, face, anchor, 0.0, Mapping::Wrap).unwrap().turn().is_none());
    let block = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 10.0)).unwrap();
    let top = v(10.0, 10.0, 10.0);
    assert!(map::FaceMap::new(&block, face_at(&block, top), top, 0.0, Mapping::Wrap).unwrap().turn().is_none());
}

/// The frame handles turn the image by: a quarter turn of the angle turns the image's x a quarter
/// turn counter-clockwise seen from outside (x becomes normal × x), on the top of a box and round
/// a cylinder alike, wrapped or projected. The normal points out of the solid, and x lies along
/// the face.
#[test]
fn the_image_frame_turns_with_the_angle_seen_from_outside() {
    let block = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 10.0)).unwrap();
    let wall = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 10.0, 20.0).unwrap();
    for (body, at, out) in [(&block, v(10.0, 10.0, 10.0), v(0.0, 0.0, 1.0)), (&wall, v(-10.0, 0.0, 10.0), v(-1.0, 0.0, 0.0))] {
        let face = face_at(body, at);
        for mapping in [Mapping::Wrap, Mapping::Project] {
            let f0 = image_frame(body, face, at, 0.0, mapping, 10.0, None).unwrap();
            let f90 = image_frame(body, face, at, std::f64::consts::FRAC_PI_2, mapping, 10.0, None).unwrap();
            assert!(len3(f0.normal - out) < 1e-9 && len3(f0.centre - at) < 1e-9, "{f0:?}");
            assert!(f0.x.dot(f0.normal).abs() < 1e-6 && (len3(f0.x) - 1.0).abs() < 1e-9, "{f0:?}");
            let turned = f0.normal.cross(f0.x);
            assert!(len3(f90.x - turned) < 1e-6, "{mapping:?}: {:?} then {:?}", f0.x, f90.x);
        }
    }
}

/// A sketch line puts the image's centre at its middle, makes it as wide as the line is long and
/// turns it the line's way: on a box's top from a sketch lying on it or above it; on a cylinder
/// from a sketch through its axis, on the side picked; on a mesh body as on the solid, also where
/// the side was picked away from the line. Drawn the
/// other way, the image is turned half round. A line with its middle off the face, one straight at
/// the face and one of no length are refused.
#[test]
fn a_sketch_line_places_the_image() {
    let pi = std::f64::consts::PI;
    let block = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 10.0)).unwrap();
    let (top, up) = (face_at(&block, v(1.0, 1.0, 10.0)), v(0.0, 0.0, 1.0));
    let on = |body: &Body, face: usize, line: &PlaceLine, mapping: Mapping| place_on_line(body, face, line, mapping, None);
    let near = |(c, w, a): (Vec3, f64, f64), centre: Vec3, width: f64, angle: f64| {
        let turn = (a - angle).rem_euclid(2.0 * pi);
        assert!(len3(c - centre) < 1e-9 && (w - width).abs() < 1e-9 && turn.min(2.0 * pi - turn) < 1e-6, "{c:?} {w} {a}");
    };
    for mapping in [Mapping::Wrap, Mapping::Project] {
        for z in [10.0, 25.0, -3.0] {
            let line = PlaceLine { from: v(4.0, 6.0, z), to: v(12.0, 6.0, z), normal: up, near: v(1.0, 1.0, 10.0) };
            near(on(&block, top, &line, mapping).unwrap(), v(8.0, 6.0, 10.0), 8.0, 0.0);
            near(on(&block, top, &PlaceLine { from: line.to, to: line.from, ..line }, mapping).unwrap(), v(8.0, 6.0, 10.0), 8.0, pi);
            near(on(&block, top, &PlaceLine { to: v(4.0, 12.0, z), ..line }, mapping).unwrap(), v(4.0, 9.0, 10.0), 6.0, pi / 2.0);
        }
        // Round Z, a sketch on the XZ plane: the line's middle is on the axis, and either side of
        // the wall is as near. The image's width runs along X seen from the front (facing −Y), and
        // against it seen from behind.
        let wall = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 10.0, 20.0).unwrap();
        let side = face_at(&wall, v(0.0, -10.0, 10.0));
        let line = PlaceLine { from: v(-4.0, 0.0, 8.0), to: v(4.0, 0.0, 8.0), normal: v(0.0, -1.0, 0.0), near: v(1.0, -9.9, 3.0) };
        near(on(&wall, side, &line, mapping).unwrap(), v(0.0, -10.0, 8.0), 8.0, 0.0);
        let behind = PlaceLine { near: v(1.0, 9.9, 3.0), ..line };
        near(on(&wall, side, &behind, mapping).unwrap(), v(0.0, 10.0, 8.0), 8.0, pi);
    }
    let line = PlaceLine { from: v(4.0, 6.0, 10.0), to: v(12.0, 6.0, 10.0), normal: up, near: v(1.0, 1.0, 10.0) };
    let mesh = as_mesh(&block);
    for facing in [None, Some(up)] {
        let placed = |line: &PlaceLine| place_on_line(&mesh, 0, line, Mapping::Wrap, facing);
        near(placed(&line).unwrap(), v(8.0, 6.0, 10.0), 8.0, 0.0);
        let off = placed(&PlaceLine { from: v(40.0, 6.0, 10.0), to: v(50.0, 6.0, 10.0), ..line }).unwrap_err().to_string();
        assert!(off.contains("not over the face"), "{facing:?}: {off}");
    }
    let drum = as_mesh(&cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 10.0, 20.0).unwrap());
    let through = PlaceLine { from: v(-4.0, 0.0, 8.0), to: v(4.0, 0.0, 8.0), normal: v(0.0, 1.0, 0.0), near: v(5.0, -8.7, 3.0) };
    let (centre, width, _) = place_on_line(&drum, 0, &through, Mapping::Wrap, Some(v(0.5, -0.87, 0.0))).unwrap();
    assert!(centre.x.abs() < 1e-9 && (centre.y + 10.0).abs() < 0.2 && (centre.z - 8.0).abs() < 1e-9 && width == 8.0, "{centre:?} {width}");
    let refused = |line: PlaceLine| on(&block, top, &line, Mapping::Wrap).unwrap_err().to_string();
    assert!(refused(PlaceLine { from: v(40.0, 6.0, 10.0), to: v(50.0, 6.0, 10.0), ..line }).contains("not over the face"));
    assert!(refused(PlaceLine { to: v(4.0, 6.0, 14.0), ..line }).contains("straight at the face"));
    assert!(refused(PlaceLine { to: line.from, ..line }).contains("no length"));
}

fn len3(a: Vec3) -> f64 {
    a.len()
}

/// Unturned, an image reads upright seen from outside: on the top of a box its width runs along
/// world X (a page on the desk seen from above), and on the bottom too; on a side, level and to
/// the right, so its height runs up the side: along X on the front (facing −Y), along Y on the
/// right (facing +X). Projected onto a cylinder's side facing −X, to the right is −Y. And the
/// relief follows: an image whose left half is light raises the top's points left of its centre.
#[test]
fn an_unturned_image_reads_upright_seen_from_outside() {
    let block = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 10.0)).unwrap();
    let wall = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 10.0, 20.0).unwrap();
    let cases = [
        (&block, v(10.0, 10.0, 10.0), Mapping::Wrap, v(1.0, 0.0, 0.0)),
        (&block, v(10.0, 10.0, 0.0), Mapping::Wrap, v(1.0, 0.0, 0.0)),
        (&block, v(10.0, 0.0, 5.0), Mapping::Wrap, v(1.0, 0.0, 0.0)),
        (&block, v(20.0, 10.0, 5.0), Mapping::Wrap, v(0.0, 1.0, 0.0)),
        (&block, v(20.0, 10.0, 5.0), Mapping::Project, v(0.0, 1.0, 0.0)),
        (&wall, v(-10.0, 0.0, 10.0), Mapping::Project, v(0.0, -1.0, 0.0)),
    ];
    for (body, at, mapping, x) in cases {
        let f = image_frame(body, face_at(body, at), at, 0.0, mapping, 10.0, None).unwrap();
        assert!(len3(f.x - x) < 1e-6, "{at:?} {mapping:?}: {:?}", f.x);
    }
    let values: Vec<f32> = (0..20 * 20).map(|i| if i % 20 < 10 { 1.0 } else { 0.0 }).collect();
    let image = Grey::new(20, 20, values).unwrap();
    let r = Relief { face: face_at(&block, v(10.0, 10.0, 10.0)), width: 10.0, ..top_relief() };
    let m = relief(&block, &image, &r).unwrap();
    let raised: Vec<&Vec3> = m.positions.iter().filter(|p| p.z > 10.5).collect();
    assert!(!raised.is_empty() && raised.iter().all(|p| p.x < 10.0 + 1e-9), "the light half is on the left (−X)");
}

/// A solid as a mesh body: its exact triangles, as a mesh import gives them.
fn as_mesh(body: &Body) -> Body {
    let spec = MeshSpec { chord: 1e-3, size: None, min_angle: MESH_MIN_ANGLE };
    let (m, _) = body.welded_mesh(&spec, None).unwrap();
    solidcraft_kernel::mesh_body(&m.positions, &m.triangles).unwrap()
}

/// The box of the first test as a mesh body (its top two triangles) takes the same white image:
/// the top's points rise 1 mm and its border stays. A side is cut until it is no longer than the
/// size asked at its ends, so a border row triangle reaches at most the size asked at the border
/// in from it: half the 0.5 mm resolution. Its frame is the solid's: the centre on the top,
/// facing up, its width along X; a point off the mesh is taken onto it.
#[test]
fn a_mesh_body_takes_a_relief_as_the_solid_does() {
    let solid = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 10.0)).unwrap();
    let body = as_mesh(&solid);
    assert!(body.is_mesh());
    let f = image_frame(&body, 0, v(10.0, 10.0, 12.0), 0.0, Mapping::Wrap, 30.0, None).unwrap();
    assert!(len3(f.centre - v(10.0, 10.0, 10.0)) < 1e-9 && len3(f.normal - v(0.0, 0.0, 1.0)) < 1e-9, "{f:?}");
    assert!(len3(f.x - v(1.0, 0.0, 0.0)) < 1e-9, "{f:?}");
    let image = flat(30, 30, 1.0);
    let started = std::time::Instant::now();
    let m = relief(&body, &image, &top_relief()).unwrap();
    println!("{} triangles in {:?}", m.triangles.len(), started.elapsed());
    assert!(closed(&m));
    let added = volume(&m) - 4000.0;
    let border = on_mesh::CUT * 0.25;
    assert!((400.0 - 80.0 * border / 2.0..=400.0).contains(&added), "{added}");
    let top = m.positions.iter().map(|p| p.z).fold(f64::MIN, f64::max);
    assert!((top - 11.0).abs() < 1e-9, "{top}");
    // The sides square to the top take none of it: their points stay on them.
    assert!(m.positions.iter().all(|p| p.z >= -1e-9 && p.x.clamp(0.0, 20.0) == p.x && p.y.clamp(0.0, 20.0) == p.y));
}

/// A relief's own mesh body takes another relief, on top of the first: a white square 6 mm wide
/// raised 1 mm at (6, 10) on the box's top (x and y from 3 to 9, and 7 to 13), then a white
/// square 4 mm wide raised 2 mm at (9, 10) (x from 7 to 11, y from 8 to 12), projected, so it
/// stands on the first one's top and over its wall at x = 9 alike. Each image's level fades over
/// the half pixel (0.25 mm and 1/6 mm) round its edge, and its smoothing spreads no wider at this
/// resolution; so where both stand in full (x from 7.5 to 8.5) the top is at 10 + 1 + 2 = 13 mm,
/// where only the second (x from 9.5 to 10.5), at 12 mm, and where only the first (x from 4 to
/// 6), at 11 mm: each less the twentieth of the resolution (0.015 mm) that each of the two may lie
/// off when its points are thinned. The body stays closed and holds more than the box.
#[test]
fn a_relief_takes_another_relief_on_its_own_mesh() {
    let solid = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 10.0)).unwrap();
    let image = flat(12, 12, 1.0);
    let first = Relief { face: face_at(&solid, v(6.0, 10.0, 10.0)), anchor: v(6.0, 10.0, 10.0), width: 6.0, resolution: 0.3, ..top_relief() };
    let once = as_body(&relief(&solid, &image, &first).unwrap()).unwrap();
    let second = Relief { anchor: v(9.0, 10.0, 11.0), width: 4.0, height: 2.0, mapping: Mapping::Project, ..first };
    let started = std::time::Instant::now();
    let m = relief(&once, &image, &second).unwrap();
    println!("{} triangles in {:?}", m.triangles.len(), started.elapsed());
    assert!(closed(&m));
    assert!(volume(&m) > 4000.0);
    for (x0, x1, want) in [(7.5, 8.5, 13.0), (9.5, 10.5, 12.0), (4.0, 6.0, 11.0)] {
        for k in 0..=100 {
            let (x, y) = (x0 + (x1 - x0) * f64::from(k % 11) / 10.0, 8.5 + 3.0 * f64::from(k) / 100.0);
            let z = top_at(&m, x, y);
            assert!((z - want).abs() <= 2.0 * 0.015 + 1e-9, "{z} at ({x}, {y}), not {want}");
        }
    }
}

/// A relief on a mesh body leaves the body's surface as it was away from its image: there it may
/// only have cut the body's triangles finer, so each of its triangles there lies in one of them.
/// The disc relief's mesh body, then a white square 4 mm wide projected over the disc's wall at
/// (30, 15). Its triangles are cut finer all over the patch (each cut halves the neighbour's
/// longest side too, which runs on across the plate's large triangles). The points those cuts left
/// far from the square used to go again, joining the first relief's points into triangles that
/// leaned out from its wall's foot across the plate; and sides on the disc's wall, which nothing
/// moved, were turned, changing the wall.
#[test]
fn a_relief_on_a_mesh_body_leaves_its_surface_away_from_the_image() {
    let (solid, image, first) = disc_relief();
    let once = as_body(&relief(&solid, &image, &first).unwrap()).unwrap();
    let Some((positions, triangles)) = once.triangle_mesh() else { panic!("no mesh") };
    let (positions, triangles) = (positions.to_vec(), triangles.to_vec());
    let second = Relief { anchor: v(30.0, 15.0, 5.5), width: 4.0, height: 1.0, resolution: 0.25, mapping: Mapping::Project, ..first };
    let m = relief(&once, &flat(8, 8, 1.0), &second).unwrap();
    assert!(closed(&m));
    // Within `t` (to rounding): on its plane, and inside its three sides.
    let within = |p: Vec3, t: &[u32; 3]| {
        let [a, b, c] = t.map(|i| positions[i as usize]);
        let n = (b - a).cross(c - a);
        let area = n.dot(n).sqrt();
        let off = |q: Vec3, r: Vec3| (r - q).cross(p - q).dot(n) / area;
        (p - a).dot(n).abs() / area <= 1e-9 && off(a, b) >= -1e-9 && off(b, c) >= -1e-9 && off(c, a) >= -1e-9
    };
    let away = |p: &Vec3| (p.x - 30.0).abs().max((p.y - 15.0).abs()) > 3.0;
    let mut checked = 0;
    for t in &m.triangles {
        let corners = t.map(|i| m.positions[i as usize]);
        if !corners.iter().all(away) {
            continue;
        }
        checked += 1;
        assert!(triangles.iter().any(|old| corners.iter().all(|&p| within(p, old))), "{corners:?} is in no triangle of the body as it was");
    }
    assert!(checked > 100, "{checked}");
}

/// The points a relief's shape does not need are taken out, and the surface stays where it was. A
/// disc (level top, steep wall) beside an even ramp, on a plate: each point of the mesh as it was
/// raised lies within a twentieth of the resolution of the mesh left, whose points are all its
/// own; the mesh is closed. The disc's top and the ramp are flat, so most of the points are on
/// nothing but flats: at most a third of the triangles are left.
///
/// The limit on triangles counts those left, not those the relief was raised with.
#[test]
fn points_the_shape_does_not_need_go_and_the_surface_stays() {
    let body = box_solid(v(0.0, 0.0, 0.0), v(40.0, 30.0, 5.0)).unwrap();
    let (w, h) = (128, 64);
    let level = |x: f64, y: f64| if x < 64.0 { f64::from((x - 32.0).det_hypot(y - 32.0) < 20.0) } else { ((x - 70.0) / 50.0).clamp(0.0, 1.0) };
    let image = Grey::new(w, h, (0..w * h).map(|i| level((i % w) as f64 + 0.5, (i / w) as f64 + 0.5) as f32).collect()).unwrap();
    let at = v(20.0, 15.0, 5.0);
    let r = Relief { face: face_at(&body, at), anchor: at, width: 32.0, height: 1.5, resolution: 0.4, ..top_relief() };
    for r in [r, Relief { engrave: true, ..r }] {
        let raw = relief_with(&body, &image, &r, true, FINER, false).unwrap();
        let m = relief(&body, &image, &r).unwrap();
        assert!(closed(&raw) && closed(&m));
        assert!(m.triangles.len() * 3 <= raw.triangles.len(), "{} of {} left", m.triangles.len(), raw.triangles.len());
        let key = |p: &Vec3| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
        let own: std::collections::HashSet<_> = raw.positions.iter().map(key).collect();
        assert!(m.positions.iter().all(|p| own.contains(&key(p))));
        for p in &raw.positions {
            let off = m.triangles.iter().map(|t| {
                let [a, b, c] = t.map(|i| m.positions[i as usize]);
                len3(solidcraft_geom::compare::closest_on_triangle(*p, a, b, c) - *p)
            });
            let off = off.fold(f64::MAX, f64::min);
            assert!(off <= 0.05 * r.resolution + 1e-12, "{off} mm off {p:?}");
        }
        let cap = (m.triangles.len() + raw.triangles.len()) / 2;
        assert_eq!(relief(&body, &image, &Relief { max_triangles: cap, ..r }).unwrap(), m);
    }
}

/// A soft hill stays soft: the triangles left lean at most 1° from the surface at their corners,
/// so two that share a side meet at no more than 2°, where the tolerance alone would let them
/// meet at far more. The hill is (1 − cos)/2 each way over 30 mm, 1 mm high: it bends by at most
/// (2π / 30)² / 2 = 0.022 a millimetre, so triangles 0.5 mm long lean 0.3° or so as meshed (less
/// than 1° / 1.5: the rougher rule does not come in), and 0.025 mm off it they could be
/// √(8 × 0.025 / 0.022) = 3 mm long and meet at 3 × 0.022 rad = 3.8°.
#[test]
fn a_soft_hill_keeps_its_softness() {
    let body = box_solid(v(0.0, 0.0, 0.0), v(40.0, 40.0, 5.0)).unwrap();
    let n = 240;
    let rise = |i: usize| 0.5 - 0.5 * (std::f64::consts::TAU * (i as f64 + 0.5) / n as f64).det_cos();
    let image = Grey::new(n, n, (0..n * n).map(|i| (rise(i % n) * rise(i / n)) as f32).collect()).unwrap();
    let at = v(20.0, 20.0, 5.0);
    let r = Relief { face: face_at(&body, at), anchor: at, ..top_relief() };
    let (raw, m) = (relief_with(&body, &image, &r, true, FINER, false).unwrap(), relief(&body, &image, &r).unwrap());
    assert!(closed(&m) && m.triangles.len() * 3 <= raw.triangles.len(), "{} of {} left", m.triangles.len(), raw.triangles.len());
    let normal = |t: &[u32; 3]| {
        let [a, b, c] = t.map(|i| m.positions[i as usize]);
        let n = (b - a).cross(c - a);
        n * (1.0 / len3(n))
    };
    let sides: std::collections::HashMap<(u32, u32), usize> =
        m.triangles.iter().enumerate().flat_map(|(i, t)| (0..3).map(move |k| ((t[k], t[(k + 1) % 3]), i))).collect();
    let mut widest = 0.0f64;
    for (&(a, b), &i) in &sides {
        let (p, q) = (m.positions[a as usize], m.positions[b as usize]);
        // On the hill: not the plate's own edges.
        if p.z > 5.0 + 1e-9 || q.z > 5.0 + 1e-9 {
            widest = widest.max(normal(&m.triangles[i]).dot(normal(&m.triangles[sides[&(b, a)]])).clamp(-1.0, 1.0).det_acos().to_degrees());
        }
    }
    assert!(widest <= 2.0 + 1e-6, "two triangles meet at {widest}°");
}

/// A relief on a mesh body leaves the body's own points alone where the image does not raise them:
/// a plate's top cut into 1 mm squares (an import's triangles, more than its flat top needs)
/// keeps every point outside a 6 mm white square raised in its middle.
#[test]
fn a_mesh_bodys_own_points_stay_outside_the_image() {
    let solid = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 4.0)).unwrap();
    let (fine, _) = solid.welded_mesh(&MeshSpec { chord: 1e-3, size: Some(1.0), min_angle: MESH_MIN_ANGLE }, None).unwrap();
    let body = solidcraft_kernel::mesh_body(&fine.positions, &fine.triangles).unwrap();
    let r = Relief { anchor: v(10.0, 10.0, 4.0), width: 6.0, resolution: 0.3, ..top_relief() };
    let m = relief(&body, &flat(12, 12, 1.0), &r).unwrap();
    assert!(closed(&m));
    let outside = |p: &&Vec3| (p.x - 10.0).abs().max((p.y - 10.0).abs()) > 3.5;
    let before: Vec<&Vec3> = fine.positions.iter().filter(outside).collect();
    assert!(before.len() > 400, "{}", before.len());
    assert!(before.iter().all(|p| m.positions.iter().any(|q| q == *p)));
    assert!((top_at(&m, 10.0, 10.0) - 5.0).abs() <= 0.015 + 1e-9);
}

/// A disc on the top of a plaque, the resolution a third of its wall's height.
fn disc_relief() -> (Body, Grey, Relief) {
    let body = box_solid(v(0.0, 0.0, 0.0), v(40.0, 30.0, 4.0)).unwrap();
    let n = 64;
    let disc = (0..n * n).map(|i| if ((i % n) as f64 - 31.5).det_hypot((i / n) as f64 - 31.5) < 20.0 { 1.0 } else { 0.0 }).collect();
    let r =
        Relief { face: face_at(&body, v(20.0, 15.0, 4.0)), anchor: v(20.0, 15.0, 4.0), width: 20.0, height: 1.5, resolution: 0.5, ..top_relief() };
    (body, Grey::new(n, n, disc).unwrap(), r)
}

/// An image laid once gives every relief of the same [`Relief::laid_for`] exactly as it is made on
/// its own, on a solid and on a mesh body: what was made before never shows in a relief.
#[test]
fn an_image_laid_once_gives_the_reliefs_made_on_their_own() {
    let (solid, image, r) = disc_relief();
    for body in [solid.clone(), as_mesh(&solid)] {
        for mapping in [Mapping::Wrap, Mapping::Project] {
            let r = Relief { mapping, ..r };
            let lifted = Relief { base: 1.0, ..r };
            for (r, others) in [
                (r, [r, Relief { engrave: true, ..r }, Relief { engrave: true, height: 1.6, ..r }]),
                (lifted, [Relief { base: -1.1, ..r }, Relief { engrave: true, ..lifted }, Relief { invert: true, ..lifted }]),
            ] {
                let laid = lay(&body, &image, &r).unwrap();
                for other in others {
                    assert_eq!(other.laid_for(), r.laid_for());
                    assert!(raise(&laid, &other).unwrap() == relief(&body, &image, &other).unwrap(), "mesh body {}: {other:?}", body.is_mesh());
                }
            }
        }
    }
    // Another width, a much taller relief, one that stands at the image's edge or an image read
    // otherwise is laid anew.
    assert_ne!(Relief { invert: true, ..r }.laid_for(), r.laid_for());
    assert_ne!(Relief { tones: Tones { blur: 0.1, ..r.tones }, ..r }.laid_for(), r.laid_for());
    assert_ne!(Relief { width: 21.0, ..r }.laid_for(), r.laid_for());
    assert_ne!(Relief { height: 3.0, ..r }.laid_for(), r.laid_for());
}

/// The height an image is laid for is within 2^¼ of the relief's own: half a step of √2.
#[test]
fn the_height_an_image_is_laid_for_is_near_the_reliefs_own() {
    let r = top_relief();
    for i in 1..400 {
        let height = 0.01 * f64::from(i);
        let off = Relief { height, ..r }.laid_for().height / height;
        assert!(off.max(1.0 / off) <= 2f64.det_powf(0.25) + 1e-12, "{height}: {off}");
    }
}

/// A watch that asks the work to stop after it was asked `left` times whether it does.
struct StopsAfter(std::sync::atomic::AtomicIsize);

impl watch::Watch for StopsAfter {
    fn cancelled(&self) -> bool {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::Relaxed) <= 0
    }
    fn progress(&self, _: &'static str, _: usize, _: usize) {}
}

/// A relief asked to stop gives no relief, wherever it was asked: in the mesher, or later.
#[test]
fn a_relief_asked_to_stop_is_not_made() {
    let (solid, image, r) = disc_relief();
    let stopped = |left: isize, f: &dyn Fn() -> bool| watch::watching(std::sync::Arc::new(StopsAfter(left.into())), f);
    for body in [solid.clone(), as_mesh(&solid)] {
        let laid = lay(&body, &image, &r).unwrap();
        assert!(stopped(isize::MAX, &|| relief(&body, &image, &r).is_ok()), "watched but not stopped, it is made");
        for left in [0, 1, 500] {
            assert!(stopped(left, &|| relief(&body, &image, &r).is_err()), "stopped after {left}");
        }
        for left in [0, 1, 2, 50] {
            assert!(stopped(left, &|| raise(&laid, &r).is_err()), "raising stopped after {left}");
        }
    }
}

/// A light image well inside a face, with dark high: light is low and nothing lies past the edge,
/// so nothing moves, its border least of all.
#[test]
fn an_inverted_light_image_has_no_rim() {
    let body = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 10.0)).unwrap();
    let face = face_at(&body, v(10.0, 10.0, 10.0));
    // Pixels of 0.1 mm, smoothed to triangles of 0.5 mm; and of 1 mm, taken as they are.
    for n in [100, 10] {
        let m = relief(&body, &flat(n, n, 1.0), &Relief { face, width: 10.0, invert: true, ..top_relief() }).unwrap();
        let top = m.positions.iter().map(|p| p.z).fold(f64::MIN, f64::max);
        assert!((top - 10.0).abs() < 1e-6, "{n} pixels: a rim to {top}");
    }
}

/// A photo stored on its side, with a note to turn it a quarter clockwise (EXIF orientation 6),
/// reads as it is meant to be seen: stored 24 × 16 with its left half light, it stands 16 × 24
/// with its top half light. Without the note it is read as stored. JPEG levels are within a few
/// eight-bit steps of those saved.
#[test]
fn a_jpeg_reads_as_it_is_meant_to_be_seen() {
    let stored = image::GrayImage::from_fn(24, 16, |x, _| image::Luma([if x < 12 { 255u8 } else { 0 }]));
    let mut jpeg = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageLuma8(stored).write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
    let plain = jpeg.into_inner();
    assert_eq!(image_info(&plain).unwrap(), ("jpeg", 24, 16));
    let read = Grey::decode(&plain).unwrap();
    assert!(read.at(4.5, 8.5) > 0.97 && read.at(19.5, 8.5) < 0.03);

    // An APP1 segment after the start marker: "Exif", a big-endian TIFF header and one entry,
    // orientation (0x0112), one short, 6.
    let tiff: &[u8] = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    let mut turned = plain[..2].to_vec();
    turned.extend([0xff, 0xe1]);
    turned.extend(u16::try_from(tiff.len() + 2).unwrap().to_be_bytes());
    turned.extend(tiff);
    turned.extend(&plain[2..]);
    assert_eq!(image_info(&turned).unwrap(), ("jpeg", 16, 24));
    let read = Grey::decode(&turned).unwrap();
    assert_eq!((read.width(), read.height()), (16, 24));
    assert!(read.at(8.5, 4.5) > 0.97 && read.at(8.5, 19.5) < 0.03);

    assert!(matches!(image_info(b"GIF89a"), Err(ReliefError::Image(e)) if e.contains("PNG or JPEG")));
    assert!(Grey::decode(&plain[..plain.len() / 4]).is_err(), "a JPEG cut short");
}

/// A 10 × 10 mm image in the middle of a 20 × 20 mm top, its left half light, its right half dark,
/// with a base offset: the dark half stands (or is sunk) by the offset, the light half by the
/// height more the way the image goes, and the face round it stays. Out of a recess as deep as it
/// is high, the light half is level with the face. Checked away from the walls, to what thinning
/// may move the surface: a twentieth of the resolution.
#[test]
fn a_base_offset_moves_the_whole_image() {
    let body = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 10.0)).unwrap();
    let image = Grey::new(100, 100, (0..10_000).map(|k| if k % 100 < 50 { 1.0 } else { 0.0 }).collect()).unwrap();
    let r = Relief { face: face_at(&body, v(10.0, 10.0, 10.0)), width: 10.0, ..top_relief() };
    for (base, engrave, invert, light, dark) in [
        (0.5, false, false, 11.5, 10.5),
        (0.5, true, false, 9.5, 10.5),
        (-1.0, false, false, 10.0, 9.0),
        (-0.5, true, false, 8.5, 9.5),
        (0.5, false, true, 10.5, 11.5),
    ] {
        for body in [body.clone(), as_mesh(&body)] {
            let m = relief(&body, &image, &Relief { base, engrave, invert, ..r }).unwrap();
            assert!(closed(&m));
            for (x, want) in [(7.5, light), (12.5, dark), (2.0, 10.0), (18.0, 10.0)] {
                let got = top_at(&m, x, 10.0);
                assert!((got - want).abs() <= 0.05 * r.resolution, "base {base}, engrave {engrave}, invert {invert}: {got} at {x}, not {want}");
            }
        }
    }
    let tiled = relief(&body, &image, &Relief { base: 0.5, tile: true, ..r });
    assert!(matches!(&tiled, Err(ReliefError::Input(e)) if e.contains("base offset")), "{tiled:?}");
}

/// The wall round an image raised to its edge is as steep all round, whether its border is light,
/// or dark and high (`invert`), or lifted by a base offset: each gives the same walls, so the
/// volumes added agree, within what a triangle more or less at a corner holds.
#[test]
fn an_edge_raised_any_way_has_the_same_wall() {
    let body = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 10.0)).unwrap();
    let r = Relief { face: face_at(&body, v(10.0, 10.0, 10.0)), width: 10.0, ..top_relief() };
    let (light, dark) = (flat(100, 100, 1.0), flat(100, 100, 0.0));
    let added = |image: &Grey, r: Relief| volume(&relief(&body, image, &r).unwrap()) - 4000.0;
    let by_light = added(&light, r);
    // Smoothed, the walls lean as far out of the edge as into it: 10 × 10 × 1 mm. The triangles
    // cut the walls' curves, by less than half a triangle of 0.25 mm all round.
    assert!((by_light - 100.0).abs() < 40.0 * 0.125, "{by_light}");
    for (how, got) in [("dark high", added(&dark, Relief { invert: true, ..r })), ("lifted", added(&dark, Relief { height: 0.01, base: 1.0, ..r }))] {
        assert!((got - by_light).abs() < 1.0, "{how}: {got}, not {by_light}");
    }
}

/// A 3 mm engraving does not fit a 2 mm plate: it would come out through the bottom, which does not
/// move. It is refused with the height that does (2 mm, found to a thousandth of the 3 asked, and to
/// the thousandth of the resolution by which the two may pass), and that height less the same is
/// made. The same on the plate as a mesh body. A raised relief of any height has nothing in its way.
#[test]
fn an_engraving_deeper_than_the_plate_is_refused_with_the_depth_that_fits() {
    let solid = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 2.0)).unwrap();
    let at = v(10.0, 10.0, 2.0);
    let image = flat(10, 10, 1.0);
    for body in [solid.clone(), as_mesh(&solid)] {
        let face = if body.is_mesh() { 0 } else { face_at(&body, at) };
        let r = Relief { face, anchor: at, width: 8.0, height: 3.0, engrave: true, ..top_relief() };
        let Err(ReliefError::Crosses { max_height, base }) = relief(&body, &image, &r) else { panic!("3 mm into 2 mm") };
        let found = 3.0 / 1000.0 + 0.5e-3;
        assert!((max_height - 2.0).abs() <= found && base == 0.0, "{max_height} {base}");
        let made = relief(&body, &image, &Relief { height: 2.0 - 2.0 * found, ..r }).unwrap();
        assert!(closed(&made) && made.positions.iter().all(|p| p.z >= 0.0));
        assert!(closed(&relief(&body, &image, &Relief { engrave: false, height: 30.0, ..r }).unwrap()));
    }
}

/// An engraving no deeper than the plate leaves something of it: one as deep to within the
/// thousandth of the resolution kept clear (0.0005 mm), or deeper by as little, is refused.
#[test]
fn an_engraving_as_deep_as_the_plate_is_refused() {
    let solid = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 2.0)).unwrap();
    let at = v(10.0, 10.0, 2.0);
    let image = flat(10, 10, 1.0);
    for body in [solid.clone(), as_mesh(&solid)] {
        let face = if body.is_mesh() { 0 } else { face_at(&body, at) };
        let deep = |height: f64| relief(&body, &image, &Relief { face, anchor: at, width: 8.0, height, engrave: true, ..top_relief() });
        for height in [1.9999, 2.0, 2.0001, 2.0004, 2.001] {
            assert!(matches!(deep(height), Err(ReliefError::Crosses { .. })), "{height}");
        }
        let made = deep(1.999).unwrap();
        let lowest = |off: f64| made.positions.iter().map(|p| p.z).filter(|z| *z > off).fold(f64::INFINITY, f64::min);
        assert!((lowest(1e-9) - 0.001).abs() < 1e-9 && lowest(-1.0) == 0.0);
    }
}

/// A body of two shells pushed into each other: a plate 2 mm thick and a pin standing 1 mm into its
/// top and 1 mm out. They pass through each other before any relief, so a relief under the pin is
/// made, but an engraving through the plate's own bottom is refused with what fits, as without it.
#[test]
fn shells_that_pass_through_each_other_hide_no_other_crossing() {
    let plate = as_mesh(&box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 2.0)).unwrap());
    let pin = as_mesh(&box_solid(v(17.0, 9.0, 1.0), v(19.0, 11.0, 3.0)).unwrap());
    let (mut points, mut triangles) = (plate.triangle_mesh().unwrap().0.to_vec(), plate.triangle_mesh().unwrap().1.to_vec());
    let (more, theirs) = pin.triangle_mesh().unwrap();
    let first = points.len() as u32;
    points.extend_from_slice(more);
    triangles.extend(theirs.iter().map(|t| t.map(|i| i + first)));
    let body = solidcraft_kernel::mesh_body(&points, &triangles).unwrap();
    let image = flat(10, 10, 1.0);
    let r =
        Relief { anchor: v(10.0, 10.0, 2.0), facing: Some(v(0.0, 0.0, 1.0)), width: 18.0, mapping: Mapping::Project, engrave: true, ..top_relief() };
    let Err(ReliefError::Crosses { max_height, .. }) = relief(&body, &image, &Relief { height: 3.0, ..r }) else { panic!("3 mm into 2 mm") };
    assert!((max_height - 2.0).abs() <= 3.0 / 1000.0 + 0.5e-3, "{max_height}");
    let sunk = relief(&body, &image, &Relief { height: 0.5, ..r }).unwrap();
    assert!(sunk.moved > 0 && sunk.positions.iter().all(|p| p.z >= 0.0));
    let raised = relief(&body, &image, &Relief { height: 0.5, engrave: false, ..r }).unwrap();
    assert!(raised.positions.iter().any(|p| (p.z - 2.5).abs() < 1e-9));
}

/// Two triangles that each crossed another before the move, and meet only during it, are a new
/// crossing. One shell: A (its apex stays, its far side goes up 8 mm) crosses the blade B at x = 1
/// before the move, and C crosses the blade D at x = 2. A then runs into D: its height at x = 2 is
/// half its far side's, and D starts at 3 mm, so three quarters of the move fit.
#[test]
fn a_crossing_is_new_between_triangles_that_each_crossed_another() {
    let mut points = vec![v(0.0, 0.0, 0.0), v(4.0, 0.5, 0.0), v(4.0, -0.5, 0.0)];
    points.extend([v(1.0, -1.0, -1.0), v(1.0, 1.0, -1.0), v(1.0, 0.0, 1.0)]);
    points.extend([v(1.5, 0.2, 4.0), v(2.5, 0.1, 4.0), v(2.5, 0.3, 4.0)]);
    points.extend([v(2.0, -1.0, 3.0), v(2.0, 1.0, 3.0), v(2.0, 0.0, 5.0), v(0.0, -10.0, 0.0)]);
    let mut to = points.clone();
    for (i, up) in [(1, 8.0), (2, 8.0), (7, 0.01), (8, 0.01)] {
        to[i].z += up;
    }
    // The four, and three that join them into one shell and cross none of them.
    let one_shell = [[0, 1, 2], [3, 4, 5], [6, 7, 8], [9, 10, 11], [0, 3, 12], [3, 9, 12], [6, 9, 12]];
    let fits = passes(&points, &to, &one_shell, 0.5).unwrap();
    assert!((fits - 0.75).abs() < 2e-3, "{fits}");
    // Without D, what crossed before the move is all that does.
    let without = one_shell.map(|t| if t == [9, 10, 11] { [3, 4, 5] } else { t });
    assert_eq!(passes(&points, &to, &without, 0.5).unwrap(), 1.0);
}

/// A box floating 2 mm above a plate 2 mm thick, 1 mm high and under the image, and a hollow as high
/// in a plate 6 mm thick, 2 mm under its top. A relief that stops short of the part is made. One that
/// ends inside it is refused, and one that ends past it as well, with the 2 mm that fit: it would
/// leave the box inside the relief, or the hollow outside the plate. Beside the image, the part is in
/// no one's way.
#[test]
fn a_relief_does_not_go_over_a_part_apart_from_it() {
    let both = |plate: f64, low: f64, hollow: bool| {
        let base = as_mesh(&box_solid(v(0.0, 0.0, 0.0), v(30.0, 20.0, plate)).unwrap());
        let part = as_mesh(&box_solid(v(9.0, 9.0, low), v(11.0, 11.0, low + 1.0)).unwrap());
        let (mut points, mut triangles) = (base.triangle_mesh().unwrap().0.to_vec(), base.triangle_mesh().unwrap().1.to_vec());
        let (more, theirs) = part.triangle_mesh().unwrap();
        let first = points.len() as u32;
        points.extend_from_slice(more);
        triangles.extend(theirs.iter().map(|t| t.map(|i| i + first)).map(|[a, b, c]| if hollow { [a, c, b] } else { [a, b, c] }));
        solidcraft_kernel::mesh_body(&points, &triangles).unwrap()
    };
    for (body, top, engrave) in [(both(2.0, 4.0, false), 2.0, false), (both(6.0, 3.0, true), 6.0, true)] {
        for mapping in [Mapping::Wrap, Mapping::Project] {
            let at = |x: f64, height: f64| {
                let r = Relief { anchor: v(x, 10.0, top), facing: Some(v(0.0, 0.0, 1.0)), width: 12.0, height, mapping, engrave, ..top_relief() };
                relief(&body, &flat(10, 10, 1.0), &r)
            };
            assert!(at(10.0, 1.9).unwrap().moved > 0);
            for height in [2.5, 4.0, 5.0] {
                let Err(ReliefError::Crosses { max_height, .. }) = at(10.0, height) else { panic!("{height} mm, engraved {engrave}") };
                assert!((max_height - 2.0).abs() <= height / 1000.0 + 0.5e-3, "{height}: {max_height}");
            }
            assert!(at(22.0, 5.0).unwrap().moved > 0);
        }
    }
}

/// A mesh body with shading of its own (here leaning out from the plate's middle, changing evenly
/// over its top) keeps it where the relief moves nothing: all of it under a black image, and under a
/// white one on every triangle with no raised corner, also those cut from the plate's two large ones.
/// The raised ones face as they lie. A body without any has none after.
#[test]
fn a_mesh_body_keeps_its_shading_beside_the_relief() {
    let plain = as_mesh(&box_solid(v(0.0, 0.0, 0.0), v(40.0, 40.0, 2.0)).unwrap());
    let (points, triangles) = plain.triangle_mesh().unwrap();
    let face = |t: &[Vec3; 3]| (t[1] - t[0]).cross(t[2] - t[0]).normalized().unwrap();
    let corners = |p: &[Vec3], t: &[u32; 3]| t.map(|i| p[i as usize]);
    let lean = |p: Vec3| (v(p.x - 20.0, p.y - 20.0, 0.0) * 0.001 + v(0.0, 0.0, 1.0)).normalized().unwrap();
    let on_top = |t: &[Vec3; 3]| t.iter().all(|p| p.z == 2.0);
    let normals: Vec<[Vec3; 3]> =
        triangles.iter().map(|t| corners(points, t)).map(|t| if on_top(&t) { t.map(lean) } else { [face(&t); 3] }).collect();
    let body = solidcraft_kernel::mesh_body_with_normals(points, triangles, &normals).unwrap();
    let r = Relief { anchor: v(20.0, 20.0, 2.0), width: 6.0, ..top_relief() };
    let black = as_body(&relief(&body, &flat(10, 10, 0.0), &r).unwrap()).unwrap();
    assert_eq!(black.triangle_corner_normals().unwrap(), body.triangle_corner_normals().unwrap());
    let made = as_body(&relief(&body, &flat(10, 10, 1.0), &r).unwrap()).unwrap();
    let ((p, t), shading) = (made.triangle_mesh().unwrap(), made.triangle_corner_normals().unwrap());
    let (mut kept, mut raised) = (0, 0);
    for (t, n) in t.iter().map(|t| corners(p, t)).zip(shading) {
        let top = on_top(&t);
        kept += usize::from(top);
        raised += usize::from(!top && face(&t).z > 0.0);
        for (p, n) in t.iter().zip(n) {
            // Mixed between corners that lean 0.028 at most, a normal is off by that cubed at most.
            let want = if top { lean(*p) } else { face(&t) };
            assert!(len3(*n - want) < 3e-5, "{n:?}, not {want:?} at {p:?}");
        }
    }
    assert!(kept > 50 && raised > 50, "{kept} kept, {raised} raised");
    assert!(as_body(&relief(&plain, &flat(10, 10, 1.0), &r).unwrap()).unwrap().triangle_corner_normals().unwrap().is_empty());
}

/// White tiles all over a side of a mesh box raise it however little: 0.01 mm, less than a twentieth
/// of the resolution, where the box has no point inside the side to raise. Black ones raise nothing.
#[test]
fn one_level_tiled_over_a_mesh_side_raises_it_however_little() {
    let solid = box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 10.0)).unwrap();
    for body in [as_mesh(&solid), solid] {
        let at = v(10.0, 10.0, 10.0);
        let face = if body.is_mesh() { 0 } else { face_at(&body, at) };
        let r = Relief { face, anchor: at, width: 5.0, height: 0.01, tile: true, resolution: 0.4, ..top_relief() };
        let made = relief(&body, &flat(10, 10, 1.0), &r).unwrap();
        assert!(made.moved > 0 && closed(&made));
        assert!(made.positions.iter().any(|p| (p.z - 10.01).abs() < 1e-9), "mesh: {}", body.is_mesh());
        assert_eq!(relief(&body, &flat(10, 10, 0.0), &r).unwrap().moved, 0);
    }
}

/// A sketch that leans at a mesh box's corner places the image on the side picked, not on the wall
/// its normal meets first: from (19, 10, 7) along (1, 0, 1) is the wall x = 20, so the middle is
/// taken straight up instead, to the top. From (15, 10, 7) the same way is the top at (18, 10, 10).
#[test]
fn a_leaning_sketch_line_places_the_image_on_the_mesh_side_picked() {
    let body = as_mesh(&box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 10.0)).unwrap());
    let up = v(0.0, 0.0, 1.0);
    for (x, want) in [(19.0, v(19.0, 10.0, 10.0)), (15.0, v(18.0, 10.0, 10.0))] {
        let line = PlaceLine { from: v(x, 8.0, 7.0), to: v(x, 12.0, 7.0), normal: v(1.0, 0.0, 1.0), near: v(15.0, 10.0, 10.0) };
        let (centre, width, angle) = place_on_line(&body, 0, &line, Mapping::Project, Some(up)).unwrap();
        assert!(centre.dist(want) < 1e-9, "{centre:?}");
        assert!((width - 4.0).abs() < 1e-9 && (angle - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "{width} {angle}");
    }
}

/// A pointed cone (10 mm in radius and height, so its sides lean 45°) takes an image. One on its
/// side that does not reach the tip leaves the tip where it is. White tiles all over raise every
/// side by the height along its normal, so the tip, where the raised sides meet, goes up by the
/// height × √2. The tip's facets, a fan of n, stand a little steeper than the cone: each runs
/// cos(π/n) as far out for its drop, so it asks for the height × √(1 + 1/cos²(π/n)), at most
/// 1.4395 times it for the 30° (n = 12) or finer the mesher turns by.
#[test]
fn a_pointed_cone_takes_an_image_beside_its_tip_and_over_it() {
    let body = solidcraft_kernel::revolve_about_axis(v(0.0, 0.0, 0.0), v(0.0, 0.0, -1.0), &[[0.0, 0.0], [10.0, 0.0], [0.0, 10.0]]).remove(0);
    let at = v(6.0, 0.0, 4.0);
    let top = |m: &ReliefMesh| m.positions.iter().copied().fold(v(0.0, 0.0, f64::MIN), |a, b| if b.z > a.z { b } else { a });
    let beside = Relief { face: face_at(&body, at), anchor: at, width: 3.0, height: 0.5, ..top_relief() };
    let m = relief(&body, &flat(10, 10, 1.0), &beside).unwrap();
    assert!(closed(&m) && m.moved > 0);
    assert!(len3(top(&m) - v(0.0, 0.0, 10.0)) < 1e-6, "{:?}", top(&m));
    let m = relief(&body, &flat(10, 10, 1.0), &Relief { tile: true, ..beside }).unwrap();
    assert!(closed(&m));
    let up = top(&m) - v(0.0, 0.0, 10.0);
    let most = 0.5 * (1.0 + 1.0 / (std::f64::consts::PI / 12.0).det_cos().det_powi(2)).sqrt();
    assert!(up.x.det_hypot(up.y) < 1e-9 && (0.5 * 2f64.sqrt() - 1e-9..=most + 1e-9).contains(&up.z), "{up:?}");
}

/// An image centred on the top of a 10 mm high block, as a mesh body, then found again on one 40 mm
/// high and 8 mm wide from its middle: straight up on its top, though a side is nearer. Without the
/// way it faced, the nearest side takes it. Where the block no longer reaches under the centre, the
/// nearest point of its top does.
#[test]
fn an_image_on_a_mesh_body_stays_on_its_side_when_the_body_grows() {
    let grown = as_mesh(&box_solid(v(6.0, 6.0, 0.0), v(14.0, 14.0, 40.0)).unwrap());
    let up = Some(v(0.0, 0.0, 1.0));
    let frame = |at: Vec3, facing: Option<Vec3>| image_frame(&grown, 0, at, 0.0, Mapping::Wrap, 4.0, facing).unwrap();
    let f = frame(v(9.0, 10.0, 11.0), up);
    assert!(len3(f.centre - v(9.0, 10.0, 40.0)) < 1e-9 && len3(f.normal - v(0.0, 0.0, 1.0)) < 1e-9, "{f:?}");
    let f = frame(v(9.0, 10.0, 11.0), None);
    assert!(len3(f.centre - v(6.0, 10.0, 11.0)) < 1e-9, "{f:?}");
    let f = frame(v(2.0, 10.0, 11.0), up);
    assert!(len3(f.centre - v(6.0, 10.0, 40.0)) < 1e-9, "{f:?}");
}

/// A vase: a cubic turned round the Z axis, so its side is a surface the points are searched for
/// on. A wrapped white image raises the side by the height along its normal, so no point of the
/// vase's mesh stands farther off the cubic (in the point's own half plane) than the height, and
/// those under the image in full stand just that; the points of the cubic looked at are 0.0025 mm
/// apart at most, and the mesh's points lie on the vase.
#[test]
fn a_wrapped_image_stands_the_height_off_a_turned_spline() {
    use solidcraft_kernel::api::record::{Loop2, Plane, Region2, Seg2, Vec2};
    let p = Vec2::new;
    let c = [p(12.0, 0.0), p(20.0, 15.0), p(6.0, 30.0), p(12.0, 45.0)];
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    let side = Seg2::Cubic { p0: c[0], p1: c[1], p2: c[2], p3: c[3] };
    let outer = Loop2 { segs: vec![line(p(0.0, 0.0), c[0]), side, line(c[3], p(0.0, 45.0)), line(p(0.0, 45.0), p(0.0, 0.0))] };
    let plane = Plane::new(v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(0.0, 0.0, 1.0)).unwrap();
    let vase = Region2 { outer, holes: Vec::new() };
    let body = solidcraft_kernel::revolve(&plane, &[vase], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().remove(0);
    let curve: Vec<[f64; 2]> = (0..=20_000)
        .map(|i| {
            let t = f64::from(i) / 20_000.0;
            let w = [(1.0 - t).det_powi(3), 3.0 * t * (1.0 - t).det_powi(2), 3.0 * t * t * (1.0 - t), t.det_powi(3)];
            [0, 1].map(|k| c.iter().zip(w).map(|(q, w)| w * if k == 0 { q.x } else { q.y }).sum())
        })
        .collect();
    let at = curve.get(6000).map(|q| v(q[0], 0.0, q[1])).unwrap();
    let started = std::time::Instant::now();
    let r = Relief { face: face_at(&body, at), anchor: at, width: 12.0, height: 0.5, ..top_relief() };
    let m = relief(&body, &flat(24, 24, 1.0), &r).unwrap();
    println!("VASE {} triangles in {:?}", m.triangles.len(), started.elapsed());
    assert!(closed(&m));
    let off = |q: &Vec3| curve.iter().map(|o| (q.x.det_hypot(q.y) - o[0]).det_hypot(q.z - o[1])).fold(f64::MAX, f64::min);
    let most = m.positions.iter().filter(|q| q.z > 1.0 && q.z < 44.0).map(off).fold(0.0, f64::max);
    assert!((most - 0.5).abs() < 2e-3, "{most}");
    let full = m.positions.iter().filter(|q| (**q - at).x.abs() < 3.0 && q.y.abs() < 3.0 && (q.z - at.z).abs() < 3.0);
    assert!(full.clone().count() > 0 && full.clone().all(|q| (off(q) - 0.5).abs() < 2e-3));
}

/// An image raised right up to the face's border climbs from it in a wall, however far from there
/// the image's own slopes are: past the widest the wall can be, the top of a 40 × 40 box is at its
/// full height all round, and at the border at the box's. White over the whole top, its edge 30 mm
/// outside; white tiles, which have no slope anywhere; dark high; a base offset; and sunk. The
/// same on the box as a mesh body. A climb of 0.2 mm, less than the resolution, takes triangles as
/// long as the resolution: twice as wide a wall. Where the image is dark along the border, the
/// border asks for nothing.
#[test]
fn an_image_raised_up_to_the_border_climbs_from_it_in_a_wall() {
    let solid = box_solid(v(0.0, 0.0, 0.0), v(40.0, 40.0, 10.0)).unwrap();
    let mesh = as_mesh(&solid);
    let at = v(20.0, 20.0, 10.0);
    let (white, black) = (flat(10, 10, 1.0), flat(10, 10, 0.0));
    let r = Relief { face: face_at(&solid, at), anchor: at, width: 100.0, resolution: 0.4, ..top_relief() };
    let cases = [
        (&white, r, 11.0),
        (&white, Relief { tile: true, width: 10.0, ..r }, 11.0),
        (&black, Relief { invert: true, ..r }, 11.0),
        (&black, Relief { base: 1.0, ..r }, 11.0),
        (&white, Relief { engrave: true, ..r }, 9.0),
        (&white, Relief { height: 0.2, ..r }, 10.2),
    ];
    let off = 0.05 * r.resolution;
    for (image, r, want) in cases {
        let bodies: &[&Body] = if r.tile { &[&solid] } else { &[&solid, &mesh] };
        for body in bodies {
            let m = relief(body, image, &r).unwrap();
            assert!(closed(&m));
            let wall = wall_at_most(if r.height < r.resolution { 2.0 * r.resolution } else { r.resolution });
            for k in 0..=50 {
                // Along two of the border's sides, clear of the corners.
                let along = 1.0 + 38.0 * f64::from(k) / 50.0 + 1e-4;
                for (x, y) in [(wall, along), (along, 40.0 - wall)] {
                    let z = top_at(&m, x, y);
                    assert!((z - want).abs() <= off + 1e-9, "{z} at ({x}, {y}), not {want}: {r:?}");
                }
                assert!((top_at(&m, 1e-9, along) - 10.0).abs() < 1e-6);
            }
        }
    }
    let small = Relief { width: 5.0, ..r };
    let border = |r: &Relief, image: &Grey| {
        let map = map::FaceMap::new(&solid, r.face, at, 0.0, r.mapping).unwrap();
        let picture = Picture::new(image, r, r.width, r.width, FINER);
        border::Border::new(&[[v(0.0, 0.0, 10.0), v(40.0, 0.0, 10.0)]], r, FINER, picture.has_detail(), |p| {
            map.image_xy(p).map(|xy| picture.level(xy))
        })
    };
    assert!(border(&small, &white).is_level() && border(&r, &black).is_level());
    assert!((border(&r, &white).size(v(20.0, 8.0, 10.0)) - (0.2 + GRADE * 8.0)).abs() < 1e-9);
}

/// A mesh body of any size takes a relief: only what the relief adds counts against the most
/// triangles it may have. The top of a 10 × 10 × 5 box in 50 × 50 squares, a fan of 200 below it
/// and no sides, is 5200 triangles, and an image 2 mm wide on it is made with at most 1000 more. Its
/// walls, 8 mm long, take triangles a tenth of a millimetre long: more than 10.
#[test]
fn a_mesh_bodys_own_triangles_do_not_count_as_the_reliefs() {
    let n = 50u32;
    let id = |i: u32, j: u32| j * (n + 1) + i;
    let mut points: Vec<Vec3> = (0..=n).flat_map(|j| (0..=n).map(move |i| v(f64::from(i) / 5.0, f64::from(j) / 5.0, 5.0))).collect();
    let mut triangles: Vec<[u32; 3]> = (0..n)
        .flat_map(|j| (0..n).map(move |i| (i, j)))
        .flat_map(|(i, j)| [[id(i, j), id(i + 1, j), id(i + 1, j + 1)], [id(i, j), id(i + 1, j + 1), id(i, j + 1)]])
        .collect();
    let rim: Vec<u32> =
        (0..n).map(|k| id(k, 0)).chain((0..n).map(|k| id(n, k))).chain((0..n).map(|k| id(n - k, n))).chain((0..n).map(|k| id(0, n - k))).collect();
    let tip = u32::try_from(points.len()).unwrap();
    points.push(v(5.0, 5.0, 0.0));
    triangles.extend((0..rim.len()).map(|k| [rim[(k + 1) % rim.len()], rim[k], tip]));
    assert_eq!(triangles.len(), 5200);
    let body = solidcraft_kernel::mesh_body(&points, &triangles).unwrap();
    let r = Relief { anchor: v(5.0, 5.0, 5.0), width: 2.0, height: 0.2, resolution: 0.2, max_triangles: 1000, ..top_relief() };
    let m = relief(&body, &flat(10, 10, 1.0), &r).unwrap();
    assert!(closed(&m) && m.triangles.len() > 1000, "{}", m.triangles.len());
    assert!((top_at(&m, 5.01, 5.02) - 5.2).abs() < 1e-9 && (top_at(&m, 1.01, 1.02) - 5.0).abs() < 1e-9);
    let refused = relief(&body, &flat(10, 10, 1.0), &Relief { max_triangles: 10, ..r });
    assert!(matches!(refused, Err(ReliefError::TooManyTriangles { .. } | ReliefError::TooFine)), "{refused:?}");
}

/// Spline mode reads the image where the mesh does, without asking the kernel: on a top, on a
/// cylinder and in a bore, turned and not, its map gives what the face's own gives (to 1e-5 mm: the
/// image's direction is measured over a short step along the face).
#[test]
fn a_spline_reads_the_image_as_the_mesh_does() {
    let block = box_solid(v(-10.0, -10.0, 0.0), v(10.0, 10.0, 20.0)).unwrap();
    let bore = cylinder(v(0.0, 0.0, -1.0), v(0.0, 0.0, 1.0), 3.0, 22.0).unwrap();
    let bored = boolean(&block, &bore, BoolOp::Cut).unwrap().unwrap();
    let rod = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 25.0, 50.0).unwrap();
    let round = |r: f64, t: f64, z: f64| v(r * det::cos(t), r * det::sin(t), z);
    let cases = [
        (&bored, v(6.0, 1.0, 20.0), vec![v(7.0, 3.0, 20.0), v(5.0, -2.0, 20.0)]),
        (&bored, round(3.0, 0.4, 10.0), vec![round(3.0, 1.4, 12.0), round(3.0, -1.0, 7.0)]),
        (&rod, round(25.0, -0.785, 25.0), vec![round(25.0, -0.4, 30.0), round(25.0, -1.5, 12.0)]),
        (&rod, round(25.0, 0.0, 25.0), vec![round(25.0, 0.5, 20.0), round(25.0, -0.5, 31.0)]),
    ];
    for (body, anchor, points) in cases {
        for angle in [0.0, 0.7] {
            let face = face_at(body, anchor);
            let map = map::FaceMap::new(body, face, anchor, angle, Mapping::Wrap).unwrap();
            let laid = spline::laid(body, &map).unwrap().2;
            for &p in &points {
                let (a, b) = (laid.image_xy(p), map.image_xy(p).unwrap());
                assert!((a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5, "{anchor:?} turned {angle}, at {p:?}: {a:?}, not {b:?}");
            }
        }
    }
}

/// A failure of the kernel's own says what to change and offers Mesh, without the kernel's words;
/// stopped work stays stopped.
#[test]
fn a_kernel_failure_says_what_to_change() {
    use solidcraft_kernel::nets::ReliefRefused;
    let said = spline::refused(ReliefRefused::Failed("SMLib failed (status 1001)".into())).to_string();
    assert!(said.contains("move the image") && said.ends_with(OR_MESH), "{said}");
    assert!(!said.contains("SMLib") && !said.contains("1001") && !said.contains("kernel"), "{said}");
    assert!(matches!(spline::refused(ReliefRefused::Stopped("stopped".into())), ReliefError::Stopped(_)));
}

/// An image white on its left half, 20 mm wide, raised 2 mm round a cylinder of radius 25: seen from
/// outside at +X the left is -Y. Spans of 0.5 mm do not follow the step down its middle to 2 % of the
/// height, so they are 1/3 mm. What is raised is the half, less one and a half spans at each of its
/// three sides on the image's edge (three spans slope down there, evenly), by 2 mm (1 + 2 / 50): the
/// layers farther out are longer. Sunk, by 2 mm (1 - 2 / 50).
#[test]
fn a_spline_relief_round_a_cylinder_follows_its_image() {
    let rod = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 25.0, 50.0).unwrap();
    let whole = std::f64::consts::PI * 625.0 * 50.0;
    let anchor = v(25.0, 0.0, 25.0);
    let half = Grey::new(40, 40, (0..1600).map(|i| if i % 40 < 20 { 1.0 } else { 0.0 }).collect()).unwrap();
    for engrave in [false, true] {
        let r = Relief { face: face_at(&rod, anchor), anchor, width: 20.0, height: 2.0, engrave, resolution: 0.5, ..top_relief() };
        let made = solidcraft_kernel::measure(&spline_relief(&rod, &half, &r).unwrap()).unwrap();
        let sign = if engrave { -1.0 } else { 1.0 };
        let want = sign * 2.0 * (10.0 - 0.5) * (20.0 - 1.0) * (1.0 + sign * 2.0 / 50.0);
        let got = made.volume - whole;
        assert!((got - want).abs() < 0.01 * want.abs(), "{got}, not {want}");
        // its middle layer, 1 mm up, runs from +X the 9.5 mm (0.38 radians) round to the left
        let y = made.centroid.y * made.volume / got;
        let middle = -(25.0 + sign) * (1.0 - det::cos(0.38)) / 0.38;
        assert!((y - middle).abs() < 0.05, "raised round y = {y}, not {middle}");
    }
}

/// A plain white image turned a little on a cylinder has no more detail than it has straight (its own
/// sides are none), so it is made at the resolution asked and adds the same volume.
#[test]
fn a_plain_image_turned_on_a_cylinder_is_a_spline_at_every_angle() {
    let rod = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 25.0, 60.0).unwrap();
    let whole = std::f64::consts::PI * 625.0 * 60.0;
    let anchor = v(25.0, 0.0, 30.0);
    let white = flat(600, 400, 1.0);
    let mut straight = None;
    for degrees in [0.0, 3.0, 5.0, 10.0, 20.0, 45.0, 90.0_f64] {
        let r =
            Relief { face: face_at(&rod, anchor), anchor, width: 40.0, height: 1.0, resolution: 0.4, angle: degrees.to_radians(), ..top_relief() };
        let made = spline_relief(&rod, &white, &r).unwrap_or_else(|e| panic!("{degrees}: {e}"));
        let added = solidcraft_kernel::measure(&made).unwrap().volume - whole;
        let first = *straight.get_or_insert(added);
        assert!((added / first - 1.0).abs() < 0.01, "turned {degrees}: {added}, not {first}");
    }
}

/// A relief stopped while it is made says it was stopped, in both modes, not that the image is wrong.
#[test]
fn a_stopped_relief_says_so() {
    let body = box_solid(v(0.0, 0.0, 0.0), v(60.0, 40.0, 10.0)).unwrap();
    let anchor = v(30.0, 20.0, 10.0);
    let r = Relief { face: face_at(&body, anchor), anchor, ..top_relief() };
    let image = flat(20, 20, 1.0);
    let stopped = |left: isize, f: &dyn Fn() -> Option<ReliefError>| watch::watching(std::sync::Arc::new(StopsAfter(left.into())), f);
    assert!(stopped(isize::MAX, &|| spline_relief(&body, &image, &r).err()).is_none(), "watched but not stopped, it is made");
    for left in [0, 1, 3] {
        for error in [stopped(left, &|| spline_relief(&body, &image, &r).err()), stopped(left, &|| relief(&body, &image, &r).err())] {
            assert!(matches!(error, Some(ReliefError::Stopped(_))), "stopped after {left}: {error:?}");
        }
    }
    // the kernel's own limit on its work
    let (made, stopped) = solidcraft_kernel::within_polls(1, || spline_relief(&body, &image, &r));
    assert!(stopped && matches!(made, Err(ReliefError::Stopped(_))), "{:?}", made.err());
}
