//! CPU-only Penumbra Tiled Final budget witness. Tracks the logical estimates
//! in wavefront film/mod, not allocator RSS or device residency. No output is
//! created; a streaming client still owns the sink, cancellation and atomic
//! publication. Keep the two paths distinct: disk raw EXR is not host PNG+EXR.

const MIB: u64 = 1 << 20;
const NATIVE_LIMIT: u64 = 2048 * MIB;
const OUTPUT_PIXELS: u64 = 33_554_432;
const TILE_PIXELS: u64 = 131_072;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Host { exr: bool },
    RawScanlines,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scene {
    pub triangles: u64,
    pub vertices: u64,
    pub faces: u64,
    pub has_transmission: bool,
    pub atlas_bytes: u64,
    pub hdr_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Estimate {
    pub sampled_tile_pixels: u64,
    pub geometry: u64,
    pub preparation: u64,
    pub film_scratch: u64,
    pub encoded_host: u64,
    /// Full file bound, even for an external sink; not always RAM.
    pub exr_file: u64,
    pub total: u64,
}

impl Estimate {
    pub fn native_work_fits(self) -> bool {
        self.total <= NATIVE_LIMIT
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidDimension,
    InvalidScene,
    Arithmetic,
}

fn plus(a: u64, b: u64) -> Result<u64, Error> {
    a.checked_add(b).ok_or(Error::Arithmetic)
}
fn times(a: u64, b: u64) -> Result<u64, Error> {
    a.checked_mul(b).ok_or(Error::Arithmetic)
}
fn sum(items: &[u64]) -> Result<u64, Error> {
    items.iter().copied().try_fold(0, plus)
}

pub fn estimate(
    width: u32,
    height: u32,
    supersampling: u32,
    scene: Scene,
    route: Route,
) -> Result<Estimate, Error> {
    let (w, h) = (u64::from(width), u64::from(height));
    let px = times(w, h)?;
    if w == 0
        || h == 0
        || w > 8192
        || h > 8192
        || px > OUTPUT_PIXELS
        || !matches!(supersampling, 1 | 2)
    {
        return Err(Error::InvalidDimension);
    }
    if scene.triangles == 0 {
        return Err(Error::InvalidScene);
    }
    let ss = u64::from(supersampling);
    let sampled_tile_pixels = times(times(w.min(256), h.min(128))?, times(ss, ss)?)?;
    assert!(sampled_tile_pixels <= TILE_PIXELS);
    let geometry = sum(&[
        times(scene.triangles, 164)?,
        times(scene.vertices, 48)?,
        times(scene.faces, 256)?,
    ])?;
    let optical = if scene.has_transmission {
        plus(144 * MIB, times(scene.triangles, 144)?)?
    } else {
        0
    };
    let preparation = sum(&[
        times(scene.triangles, 488)?,
        MIB,
        optical,
        scene.atlas_bytes,
        scene.hdr_bytes,
        times(w, 16)?,
        4096,
    ])?;
    let band = times(times(w, h.min(128))?, 16)?;
    let tile = times(sampled_tile_pixels, 272)?; // 240 + PATH_EXTRA_BYTES (11*16-144).
    let exr_bound = sum(&[times(px, 16)?, times(h, 16)?, 4096])?;
    let (film_scratch, encoded_host, exr_file) = match route {
        Route::Host { exr } => (
            sum(&[tile, times(px, 4)?, band])?,
            sum(&[times(px, 8)?, 65536, if exr { exr_bound } else { 0 }])?,
            if exr { exr_bound } else { 0 },
        ),
        Route::RawScanlines => (
            plus(tile, band)?,
            // Production raw trace still keeps a conservative baseline tile
            // encoded allowance plus tile EXR when the original option is on;
            // this witness models raw EXR with that admission flag enabled.
            sum(&[
                times(sampled_tile_pixels, 8)?,
                65536,
                times(sampled_tile_pixels, 16)?,
                times(h.min(128) * ss, 16)?,
                4096,
            ])?,
            exr_bound,
        ),
    };
    Ok(Estimate {
        sampled_tile_pixels,
        geometry,
        preparation,
        film_scratch,
        encoded_host,
        exr_file,
        total: sum(&[geometry, preparation, film_scratch, encoded_host])?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const DENSE: Scene = Scene {
        triangles: 1_200_000,
        vertices: 660_000,
        faces: 1_000,
        has_transmission: true,
        atlas_bytes: 32 * MIB,
        hdr_bytes: 64 * MIB,
    };

    #[test]
    fn native_8k_output_reserves_full_file_not_its_supersampled_grid() {
        let a = estimate(7680, 4320, 2, DENSE, Route::Host { exr: true }).unwrap();
        let b = estimate(7680, 4320, 1, DENSE, Route::Host { exr: true }).unwrap();
        assert_eq!(a.sampled_tile_pixels, 131_072);
        assert_eq!(a.exr_file, 530_914_816);
        assert_eq!(a.exr_file, b.exr_file);
        assert_eq!(a.total - b.total, (131_072 - 32_768) * 272);
    }

    #[test]
    fn streaming_can_be_below_work_budget_without_claiming_host_8k_support() {
        let host = estimate(7680, 4320, 2, DENSE, Route::Host { exr: true }).unwrap();
        let raw = estimate(7680, 4320, 2, DENSE, Route::RawScanlines).unwrap();
        assert!(!host.native_work_fits());
        assert!(raw.native_work_fits());
        assert_eq!(raw.exr_file, host.exr_file);
        assert!(host.total - raw.total > 900 * MIB - 32 * MIB);
    }

    #[test]
    fn valid_dense_4k_case_does_not_inherit_the_8k_refusal() {
        let a = estimate(3840, 2160, 2, DENSE, Route::Host { exr: true }).unwrap();
        assert!(a.native_work_fits());
        assert_eq!(a.sampled_tile_pixels, 131_072);
    }

    #[test]
    fn optical_atlas_and_hdr_overlap_cannot_spend_the_same_final_byte() {
        let baseline = estimate(7680, 4320, 2, DENSE, Route::RawScanlines).unwrap();
        let spare = NATIVE_LIMIT - baseline.total;
        let edge_scene = Scene {
            atlas_bytes: DENSE.atlas_bytes + spare,
            ..DENSE
        };
        let edge = estimate(7680, 4320, 2, edge_scene, Route::RawScanlines).unwrap();
        assert_eq!(edge.total, NATIVE_LIMIT);
        assert!(edge.native_work_fits());

        // No independently fitting input entitles the caller to reuse the
        // already occupied bytes as another live section of the same job.
        let overlap = Scene {
            hdr_bytes: edge_scene.hdr_bytes + 1,
            ..edge_scene
        };
        let overflow = estimate(7680, 4320, 2, overlap, Route::RawScanlines).unwrap();
        assert_eq!(overflow.total, NATIVE_LIMIT + 1);
        assert!(!overflow.native_work_fits());
        assert_eq!(edge.exr_file, overflow.exr_file);
    }

    #[test]
    fn invalid_caps_and_overflow_fail_closed() {
        assert_eq!(
            estimate(8192, 8192, 2, DENSE, Route::RawScanlines),
            Err(Error::InvalidDimension)
        );
        assert_eq!(
            estimate(0, 4320, 2, DENSE, Route::RawScanlines),
            Err(Error::InvalidDimension)
        );
        assert_eq!(
            estimate(7680, 4320, 3, DENSE, Route::RawScanlines),
            Err(Error::InvalidDimension)
        );
        assert_eq!(
            estimate(
                7680,
                4320,
                2,
                Scene {
                    triangles: u64::MAX,
                    ..DENSE
                },
                Route::RawScanlines
            ),
            Err(Error::Arithmetic)
        );
    }
}
