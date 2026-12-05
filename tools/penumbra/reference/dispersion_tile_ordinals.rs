//! CPU source-linked regression for RGB band/ordinal identity in tiled films.
//! rustc --edition 2024 --test -O dispersion_tile_ordinals.rs
//! Set PENUMBRA_BAND_SHADER to audit an alternate retained WGSL snapshot.
//! This is an address/RNG proof, not a spectral-light-transport image test.
const WGSL: &str = include_str!("../../../crates/gpu/src/wavefront/wavefront.wgsl");
const CORE: &str = include_str!("../../../crates/gpu/src/wavefront/core.rs");
const FILM: &str = include_str!("../../../crates/gpu/src/wavefront/film.rs");

fn hash32(input: u32) -> u32 {
    let a = (input ^ (input >> 16)).wrapping_mul(0x7feb352d);
    let b = (a ^ (a >> 15)).wrapping_mul(0x846ca68b);
    b ^ (b >> 16)
}

fn band(pixel: u32, seed: u32, ordinal: u32) -> usize {
    ((hash32(pixel ^ seed ^ 0x4f505449) % 3 + ordinal % 3) % 3) as usize
}

fn compact(s: &str) -> String {
    s.chars().filter(|c| !c.is_ascii_whitespace()).collect()
}

#[test]
fn production_band_call_sites_share_full_sampled_raster() {
    let override_source =
        std::env::var_os("PENUMBRA_BAND_SHADER").map(|path| std::fs::read_to_string(path).unwrap());
    let wgsl = compact(override_source.as_deref().unwrap_or(WGSL));
    // Link the CPU model to live shader rules instead of silently modeling
    // a corrected algorithm while a split branch still calls it differently.
    for snippet in [
        "return vec2(tile_pixel%camera.dims.x,tile_pixel/camera.dims.x)+camera.film_window.zw;",
        "return xy.y*camera.film_window.x+xy.x;",
        "let pixel=full_film_index(full_film_xy(tile_pixel));",
        "return (hash32(pixel ^ camera.dims.z ^ 0x4f505449u) % 3u + camera.dims.w % 3u) % 3u;",
        "let lane=camera_band(i);",
        "let n_glass=select(glass.w,optics[camera_band(i)],optics.x!=optics.z);",
        "let a=(input^(input>>16u))*0x7feb352du;",
        "let b=(a^(a>>15u))*0x846ca68bu;",
    ] {
        assert!(
            wgsl.contains(&compact(snippet)),
            "shader contract missing: {snippet}"
        );
    }
    let core = compact(CORE);
    assert!(core.contains("self.sample=0;"));
    assert!(core.contains("queue.write_buffer(&self.params,124,&self.sample.to_le_bytes());"));
    assert!(core.contains("self.sample+=1;"));
    let film = compact(FILM);
    assert!(film.contains("[fw,fh,x*scale,y*scale]"));
}

#[test]
fn ragged_tiles_and_supersampling_keep_channel_and_sample_ordinal() {
    let mut matched = 0u32;
    let mut old_split_mismatches = 0u32;
    for scale in [1, 2] {
        let [w, h] = [13, 11];
        let [fw, fh] = [w * scale, h * scale];
        // Nonzero odd output offsets, independent width/height, clipped
        // bottom and right edges, plus odd subpixel positions at 2x.
        for ty in (0..h).step_by(5) {
            for tx in (0..w).step_by(7) {
                let tw = (w - tx).min(7) * scale;
                let th = (h - ty).min(5) * scale;
                for sy in 0..th {
                    for sx in 0..tw {
                        let local = sy * tw + sx;
                        let mapped = (local / tw + ty * scale) * fw + local % tw + tx * scale;
                        let direct = (ty * scale + sy) * fw + tx * scale + sx;
                        assert_eq!(mapped, direct);
                        assert!(direct < fw * fh);
                        for seed in [0, 5, 0xdead_beef, u32::MAX] {
                            for start in [0, 1, 2, 17, 16_380] {
                                let mut counts = [0; 3];
                                for ordinal in start..start + 3 {
                                    let primary = band(direct, seed, ordinal);
                                    let shade = band(mapped, seed, ordinal);
                                    assert_eq!(primary, shade);
                                    counts[shade] += 1;
                                    matched += 1;
                                    // Split #26451 used local index for
                                    // shade while primary used global index.
                                    old_split_mismatches +=
                                        u32::from(primary != band(local, seed, ordinal));
                                }
                                assert_eq!(counts, [1; 3]);
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(matched, 42_900);
    assert!(old_split_mismatches > matched / 2);
    println!("full-sampled matches {matched}; old split different band {old_split_mismatches}");
}
