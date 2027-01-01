use std::cell::Cell;
use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::sync::Arc;

use super::*;
use crate::job::SpotConeOptions;
use crate::lighting::environment::{EnvironmentSource, SkyGradient};

fn never() -> bool {
    false
}
fn request(width: u32, surroundings: Surroundings, fixtures: Vec<Fixture>) -> PanoramaRequest {
    PanoramaRequest { origin_mm: [0.0; 3], width, surroundings, fixtures }
}
fn dark(width: u32, fixtures: Vec<Fixture>) -> Panorama {
    Panorama::render(&request(width, Surroundings::Even([0.0; 3]), fixtures), &never).unwrap()
}
/// What a small card at the origin with this unit normal receives from `pixels` of a map read as the
/// renderers read one: each texel even over its solid angle. Worked out from the public mapping here,
/// not with the map's own functions.
fn received(pixels: &[[f32; 3]], width: usize, normal: [f64; 3]) -> [f64; 3] {
    let height = width / 2;
    let mut sum = [0.0; 3];
    for (at, rgb) in pixels.iter().enumerate() {
        let (row, column) = (at / width, at % width);
        let (top, bottom) = (PI * row as f64 / height as f64, PI * (row + 1) as f64 / height as f64);
        let middle = 0.5 * (top + bottom);
        let phi = TAU * (column as f64 + 0.5) / width as f64;
        let d = [middle.sin() * phi.cos(), middle.sin() * phi.sin(), middle.cos()];
        let cosine: f64 = d.iter().zip(normal).map(|(a, b)| a * b).sum();
        let weight = (top.cos() - bottom.cos()) * TAU / width as f64 * cosine.max(0.0);
        for (sum, v) in sum.iter_mut().zip(rgb) {
            *sum += f64::from(*v) * weight;
        }
    }
    sum
}
fn close(got: f64, want: f64, part: f64) -> bool {
    (got - want).abs() <= part * want.abs().max(1e-12)
}
/// A panel across the seam: 1000 mm along +X, half a metre wide and 0.3 m high, shining back.
fn across_the_seam() -> AreaLight {
    AreaLight { center: [1000.0, 0.0, 0.0], u: [0.0, 0.0, 150.0], v: [0.0, 250.0, 0.0], radiance: [12.0, 3.0, 0.5] }
}
/// The light of an even panel on a card that faces its middle squarely (the textbook configuration
/// factor of a point to a parallel rectangle, four quarters of it), for a radiance of 1.
fn facing_panel(half_width: f64, half_height: f64, distance: f64) -> f64 {
    let (x, y) = (half_width / distance, half_height / distance);
    let (a, b) = ((1.0 + x * x).sqrt(), (1.0 + y * y).sqrt());
    2.0 * (x / a * (y / a).atan() + y / b * (x / b).atan())
}

#[test]
fn an_even_surrounding_of_four_stays_four_everywhere_and_through_the_file() {
    let map = Panorama::render(&request(64, Surroundings::Even([4.0; 3]), Vec::new()), &never).unwrap();
    assert_eq!((map.width(), map.height()), (64, 32));
    assert!(map.pixels().iter().all(|rgb| *rgb == [4.0; 3]));
    // A card in an even surrounding receives π times its radiance, whichever way it faces.
    for normal in [[0.0, 0.0, 1.0], [0.6, 0.0, -0.8], [0.0, -1.0, 0.0]] {
        assert!(received(map.pixels(), 64, normal).iter().all(|e| close(*e, 4.0 * PI, 2e-3)));
    }
    let read = EnvironmentSource::hdr(map.hdr(Orientation::Solidcraft, &never).unwrap(), 0.0, 1.0, false).unwrap();
    assert_eq!(read.info().color_policy, "declared_linear_srgb_d65");
    assert!(read.prepare(&CancelToken::default()).unwrap().texels().iter().all(|t| t.rgb == [4.0; 3]));
}

/// 4 x 2 pixels, each its own colour and all brighter than 1.
fn picture() -> Vec<u8> {
    let mut bytes = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\nPRIMARIES=0.64 0.33 0.30 0.60 0.15 0.06 0.3127 0.3290\n\n-Y 2 +X 4\n".to_vec();
    for i in 0..8_u8 {
        // 128..135 halves of 2^(132-128) / 128: 8 to 8.4.
        bytes.extend_from_slice(&[128 + i, 64, 32 + i, 132]);
    }
    bytes
}

#[test]
fn the_surroundings_turn_and_intensity_are_applied_once() {
    let source = Arc::new(EnvironmentSource::hdr(picture(), FRAC_PI_2, 2.0, false).unwrap());
    let map = Panorama::render(&request(64, Surroundings::Map(source), Vec::new()), &never).unwrap();
    let read = EnvironmentSource::hdr(map.hdr(Orientation::Solidcraft, &never).unwrap(), 0.0, 1.0, false).unwrap();
    let read = read.prepare(&CancelToken::default()).unwrap();
    for quarter in 0..4_u8 {
        for (row, z) in [(0, 0.5_f64), (1, -0.5)] {
            // The source's column i is centred on (i + 1/2) quarter turns; the turn takes it one on.
            let phi = (f64::from(quarter) + 1.5) * FRAC_PI_2;
            let around = (1.0 - z * z).sqrt();
            let (rgb, _) = read.evaluate(Vec3::new(around * phi.cos(), around * phi.sin(), z)).unwrap();
            let code = f32::from(quarter + 4 * row);
            // Mantissa · 2^(132 - 136), twice for the intensity.
            assert_eq!(rgb, [(128.0 + code) / 8.0, 8.0, (32.0 + code) / 8.0], "quarter {quarter}, row {row}");
        }
    }
    // A turn that cuts the source's columns anywhere keeps what the whole sphere sends.
    let whole = |rotation: f64, width: u32| {
        let source = Arc::new(EnvironmentSource::hdr(picture(), rotation, 1.0, false).unwrap());
        let map = Panorama::render(&request(width, Surroundings::Map(source), Vec::new()), &never).unwrap();
        let (up, down) = (received(map.pixels(), width as usize, [0.0, 0.0, 1.0]), received(map.pixels(), width as usize, [0.0, 0.0, -1.0]));
        [up[0], up[2], down[0], down[2]]
    };
    let straight = whole(0.0, 64);
    for (rotation, width) in [(0.123, 64), (-2.5, 64), (1.0, 98)] {
        assert!(whole(rotation, width).iter().zip(straight).all(|(a, b)| close(*a, b, 2e-3)), "{rotation} {width}");
    }
    let sky = Arc::new(EnvironmentSource::sky(SkyGradient { zenith: [9.0, 0.0, 0.0], ..Default::default() }, 0.4, 3.0).unwrap());
    let map = Panorama::render(&request(128, Surroundings::Map(sky), Vec::new()), &never).unwrap();
    // Near +Z the sky is its zenith colour, three times.
    assert!(close(f64::from(map.pixels()[0][0]), 27.0, 0.02), "{:?}", map.pixels()[0]);
}

#[test]
fn a_coloured_panel_over_the_seam_is_whole_at_its_true_angle() {
    let light = across_the_seam();
    let map = dark(512, vec![Fixture::Area(light)]);
    assert_eq!(map.placed(), [Placed::AsSeen]);
    let at = |degrees: f64, down: f64| {
        let column = (degrees.rem_euclid(360.0) / 360.0 * 512.0) as usize;
        map.pixels()[((90.0 + down) / 180.0 * 256.0) as usize * 512 + column]
    };
    // Its sides are atan(250 / 1000) = 14.04° to the left and right of +X, its top 8.53° up.
    for (degrees, lit) in [(0.1, true), (-0.1, true), (13.0, true), (-13.0, true), (15.0, false), (-15.0, false), (180.0, false)] {
        assert_eq!(at(degrees, 0.0), if lit { [12.0, 3.0, 0.5] } else { [0.0; 3] }, "{degrees}");
    }
    assert!(at(0.1, -7.5) == [12.0, 3.0, 0.5] && at(0.1, 7.5) == [12.0, 3.0, 0.5] && at(0.1, 9.5) == [0.0; 3]);
    // The same texels left and right of the seam.
    for row in map.pixels().chunks(512) {
        assert!((0..256).all(|i| row[i].iter().zip(row[511 - i]).all(|(a, b)| (a - b).abs() <= 0.12)));
    }
    // A diffuse card at the origin receives what the panel itself sends it.
    let want = facing_panel(250.0, 150.0, 1000.0);
    let read = EnvironmentSource::hdr(map.hdr(Orientation::Solidcraft, &never).unwrap(), 0.0, 1.0, false).unwrap();
    let read: Vec<[f32; 3]> = read.prepare(&CancelToken::default()).unwrap().texels().iter().map(|t| t.rgb).collect();
    for (pixels, part) in [(map.pixels(), 2e-3), (&read[..], 2e-3 + 1.0 / 256.0)] {
        let got = received(pixels, 512, [1.0, 0.0, 0.0]);
        for (got, radiance) in got.iter().zip(light.radiance) {
            assert!(close(*got, want * radiance, part), "{got} {}", want * radiance);
        }
        assert_eq!(received(pixels, 512, [-1.0, 0.0, 0.0]), [0.0; 3]);
    }
    let (peak, direction) = map.peak();
    assert!(peak == [12.0, 3.0, 0.5] && direction[0] > 0.96, "{peak:?} {direction:?}");
}

#[test]
fn moving_the_origin_moves_the_panel_and_leaving_it_out_takes_it_away() {
    let light = Fixture::Area(across_the_seam());
    let even = Surroundings::Even([0.25; 3]);
    let from = |origin_mm: [f64; 3], fixtures: Vec<Fixture>| {
        Panorama::render(&PanoramaRequest { origin_mm, ..request(512, even.clone(), fixtures) }, &never).unwrap()
    };
    let less = |map: &Panorama, normal: [f64; 3]| received(map.pixels(), 512, normal)[0];
    // Half as far away: 12 in place of 0.25 over the larger panel.
    let near = from([500.0, 0.0, 0.0], vec![light]);
    let want = 0.25 * PI + 11.75 * facing_panel(250.0, 150.0, 500.0);
    assert!(close(less(&near, [1.0, 0.0, 0.0]), want, 2e-3), "{} {want}", less(&near, [1.0, 0.0, 0.0]));
    // From one metre on along +Y the panel is 45° back, across the line to its middle.
    let aside = from([0.0, 1000.0, 0.0], vec![light]);
    assert_eq!(aside.pixels()[128 * 512 + 512 * 7 / 8], [12.0, 3.0, 0.5]);
    assert_eq!(aside.pixels()[128 * 512], [0.25; 3]);
    // From behind it is dark, and hides what is behind it.
    let behind = from([2000.0, 0.0, 0.0], vec![light]);
    assert_eq!(behind.placed(), [Placed::LeftOut(Reason::FacesAway)]);
    assert_eq!((behind.pixels()[128 * 512 + 256], behind.pixels()[128 * 512]), ([0.0; 3], [0.25; 3]));
    // On the panel there is no direction to it.
    assert_eq!(from([1000.0, 20.0, 5.0], vec![light]).placed(), [Placed::LeftOut(Reason::AtOrigin)]);
    assert!(from([0.0; 3], Vec::new()).pixels().iter().all(|rgb| *rgb == [0.25; 3]));
}

#[test]
fn lights_at_the_poles_fill_whole_rows() {
    let up = AreaLight { center: [0.0, 0.0, 100.0], u: [0.0, 40.0, 0.0], v: [40.0, 0.0, 0.0], radiance: [5.0; 3] };
    let sun = Sun { direction: [0.0, 0.0, -2.0], angular_radius_rad: 0.2, radiance: [7.0, 0.0, 0.0] };
    let map = dark(256, vec![Fixture::Area(up), Fixture::Sun(sun)]);
    assert_eq!(map.placed(), [Placed::AsSeen; 2]);
    assert!(map.pixels()[..256].iter().all(|rgb| *rgb == [5.0; 3]));
    assert!(map.pixels()[127 * 256..].iter().all(|rgb| *rgb == [7.0, 0.0, 0.0]));
    let got = received(map.pixels(), 256, [0.0, 0.0, 1.0])[0];
    assert!(close(got, 5.0 * facing_panel(40.0, 40.0, 100.0), 3e-3), "{got}");
    // A disc of angular radius a lights a surface facing it with π sin² a times its radiance.
    let got = received(map.pixels(), 256, [0.0, 0.0, -1.0])[0];
    assert!(close(got, 7.0 * PI * 0.2_f64.sin().powi(2), 5e-3), "{got}");
}

fn point(position_mm: [f64; 3]) -> PunctualLightOptions {
    PunctualLightOptions { position_mm, color: [1.0, 0.5, 0.25], intensity: 8.0, reference_distance_mm: 100.0, minimum_distance_mm: 10.0, cone: None }
}

#[test]
fn lights_without_a_size_keep_their_light_on_a_card() {
    for width in [64, 256, 1024] {
        // 50 mm away with its value given at 100 mm: four times the light.
        let map = dark(width, vec![Fixture::Punctual(point([0.0, 30.0, 40.0]))]);
        let Placed::Disc { radius_rad } = map.placed()[0] else { panic!("{:?}", map.placed()) };
        // One and a half rows, and half a degree at least.
        assert!(close(radius_rad, (1.5 * TAU / f64::from(width)).max(PI / 360.0), 1e-12));
        let got = received(map.pixels(), width as usize, [0.0, 0.6, 0.8]);
        assert!(got.iter().zip([32.0, 16.0, 8.0]).all(|(a, b)| close(*a, b, 2e-3)), "{width}: {got:?}");
        // A card turned away by 60° gets half.
        let (x, [_, y, z]) = (0.75_f64.sqrt(), [0.0, 0.3, 0.4]);
        let got = received(map.pixels(), width as usize, [x, y, z])[0];
        assert!(close(got, 16.0, 1e-2), "{width}: {got}");
        let (_, [_, y, z]) = map.peak();
        assert!(y * 0.6 + z * 0.8 > 1.5 * f64::from(width) / f64::from(width + 8) - 0.5, "{y} {z}");
    }
    let sun = Sun { direction: [1.0, 1.0, 0.0], angular_radius_rad: 0.001, radiance: [1e6; 3] };
    let hard = Fixture::Directional { direction: [0.0, 0.0, 5.0], incident: [3.0, 2.0, 1.0] };
    let map = dark(256, vec![Fixture::Sun(sun)]);
    assert!(matches!(map.placed(), [Placed::Disc { .. }]), "{:?}", map.placed());
    let got = received(map.pixels(), 256, [0.5_f64.sqrt(), 0.5_f64.sqrt(), 0.0])[0];
    assert!(close(got, PI * 1e6 * 0.001_f64.sin().powi(2), 2e-3), "{got}");
    let map = dark(256, vec![hard]);
    assert!(close(received(map.pixels(), 256, [0.0, 0.0, 1.0])[2], 1.0, 2e-3));
}

#[test]
fn lights_that_send_nothing_say_why() {
    let cone = SpotConeOptions { emitted_axis: [0.0, 0.0, -3.0], inner_half_angle_radians: 0.2, outer_half_angle_radians: 0.5 };
    let spot = |x: f64| Fixture::Punctual(PunctualLightOptions { cone: Some(cone), ..point([x, 0.0, 100.0]) });
    let small = AreaLight { center: [0.0, 300.0, 0.0], u: [0.1, 0.0, 0.0], v: [0.0, 0.0, 0.1], radiance: [1.0; 3] };
    let map = dark(
        128,
        vec![
            spot(0.0),
            spot(100.0),
            Fixture::Punctual(point([0.0, 0.0, 9.0])),
            Fixture::Punctual(point([0.0; 3])),
            Fixture::Punctual(PunctualLightOptions { intensity: 0.0, ..point([0.0, 50.0, 0.0]) }),
            Fixture::Area(across_the_seam()),
            Fixture::Punctual(point([1500.0, 0.0, 0.0])),
            Fixture::Punctual(point([900.0, 0.0, 0.0])),
            Fixture::Directional { direction: [1.0, 0.0, 0.0], incident: [1.0; 3] },
            Fixture::Directional { direction: [0.0, 1.0, 0.0], incident: [0.0; 3] },
            Fixture::Directional { direction: [0.0, -1.0, 0.0], incident: [1e9, 0.0, 0.0] },
            Fixture::Area(small),
        ],
    );
    let left = |reason| Some(Placed::LeftOut(reason));
    let placed: Vec<Option<Placed>> = map.placed().iter().map(|p| matches!(p, Placed::LeftOut(_)).then_some(*p)).collect();
    assert_eq!(
        placed,
        [
            None,
            left(Reason::OutsideCone),
            left(Reason::TooClose),
            left(Reason::AtOrigin),
            left(Reason::Dark),
            None,
            left(Reason::Hidden),
            None,
            left(Reason::Hidden),
            left(Reason::Dark),
            left(Reason::TooBright),
            None,
        ]
    );
    // u x v of the small panel is -Y, towards the origin: 0.04 mm² seen from 300 mm.
    assert!(matches!(map.placed()[11], Placed::Disc { .. }));
    let map = dark(128, vec![Fixture::Area(small)]);
    let got = received(map.pixels(), 128, [0.0, 1.0, 0.0])[0];
    assert!(close(got, 0.04 / 90000.0, 1e-2), "{got}");
}

#[test]
fn files_keep_bright_values_and_say_how_they_are_turned() {
    let panel = AreaLight { radiance: [90000.0, 1.0, 0.01], ..across_the_seam() };
    let sky = Arc::new(EnvironmentSource::sky(SkyGradient::default(), 0.0, 1.0).unwrap());
    let map = Panorama::render(
        &PanoramaRequest { origin_mm: [1.5, -2.0, 3.0], ..request(256, Surroundings::Map(sky), vec![Fixture::Area(panel)]) },
        &never,
    )
    .unwrap();
    let hdr = map.hdr(Orientation::Solidcraft, &never).unwrap();
    assert!(String::from_utf8_lossy(&hdr[..600]).contains("# Origin in the design (mm): 1.5 -2 3\n"));
    let read = EnvironmentSource::hdr(hdr, 0.0, 1.0, false).unwrap().prepare(&CancelToken::default()).unwrap();
    assert_eq!(read.dimensions(), [256, 128]);
    for (texel, want) in read.texels().iter().zip(map.pixels()) {
        let largest = want.iter().copied().fold(0.0, f32::max);
        assert!(texel.rgb.iter().zip(want).all(|(a, b)| (a - b).abs() <= largest / 256.0), "{:?} {want:?}", texel.rgb);
    }
    // The other orientation has each row the other way round, from the same seam.
    let turned = map.oriented(Orientation::Openexr);
    assert!(turned.chunks(256).zip(map.pixels().chunks(256)).all(|(a, b)| a.iter().eq(b.iter().rev())));
    for (orientation, declared) in [(Orientation::Solidcraft, false), (Orientation::Openexr, true)] {
        let exr = map.exr(orientation, &never).unwrap();
        let head = String::from_utf8_lossy(&exr[..2000]).into_owned();
        // One byte, 0: latitude-longitude.
        assert_eq!(head.contains("envmap\0envmap\0\u{1}\0\0\0\0"), declared);
        assert!(head.contains("scene") || head.contains("Linear sRGB/D65"));
        // The last row's last blue, green and red values end the three colour planes, in file order.
        let (end, plane) = (exr.len(), 256 * 4);
        let last = map.oriented(orientation)[127 * 256 + 255];
        for (channel, back) in [(0, 0), (1, 1), (2, 2)] {
            let at = end - back * plane;
            assert_eq!(exr[at - 4..at], last[channel].to_le_bytes(), "{orientation:?} {channel}");
        }
    }
}

#[test]
fn stopping_and_bad_sizes_give_no_map() {
    let asked = Cell::new(0);
    let stop = || {
        asked.set(asked.get() + 1);
        asked.get() > 40
    };
    let light = vec![Fixture::Area(across_the_seam())];
    let e = Panorama::render(&request(256, Surroundings::Even([1.0; 3]), light.clone()), &stop).unwrap_err();
    assert_eq!(e.code, ErrorCode::Cancelled);
    let map = dark(64, light);
    assert_eq!(map.hdr(Orientation::Solidcraft, &|| true).unwrap_err().code, ErrorCode::Cancelled);
    assert_eq!(map.exr(Orientation::Openexr, &|| true).unwrap_err().code, ErrorCode::Cancelled);
    for width in [0, 2, 62, 65, MAX_WIDTH + 2, u32::MAX] {
        assert!(Panorama::render(&request(width, Surroundings::Even([1.0; 3]), Vec::new()), &never).is_err(), "{width}");
    }
    for origin_mm in [[f64::NAN, 0.0, 0.0], [0.0, 1e10, 0.0]] {
        assert!(Panorama::render(&PanoramaRequest { origin_mm, ..request(64, Surroundings::Even([1.0; 3]), Vec::new()) }, &never).is_err());
    }
    assert!(Panorama::render(&request(64, Surroundings::Even([1e9; 3]), Vec::new()), &never).is_err());
}
