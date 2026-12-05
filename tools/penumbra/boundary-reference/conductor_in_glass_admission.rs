//! Standalone bonded material admission and software-Vulkan handoff fixture.
//! The contact witness comes from numerical geometry qualification and is
//! not manufactured here. Optical constants are synthetic; their presence
//! is not a claim about a CAD part's alloy. Compile with rustc --test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refusal {
    ContactNotCertified,
    StaleSceneCapture,
    WrongMaterialOwnership,
    UnsupportedMaterial,
    MissingAbsoluteConstants,
    BandMismatch,
    InvalidOptics,
    PathAlreadyAttenuated,
    InvalidPath,
}

#[derive(Clone, Copy)]
enum OpticalData {
    ExplicitSynthetic { wavelength_nm: f32, n: f32, k: f32 },
    AirF0([f32; 3]),
}

#[derive(Clone, Copy)]
struct DielectricBand {
    capture_revision: u64,
    occurrence: u32,
    wavelength_nm: f32,
    ior: f32,
    sigma_per_mm: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MetalClosure {
    SmoothBulk,
    RoughBulk,
    Coated,
}

#[derive(Clone, Copy)]
struct MetalBand {
    capture_revision: u64,
    occurrence: u32,
    closure: MetalClosure,
    optical: OpticalData,
}

struct ContactWitness {
    capture_revision: u64,
    interface_id: u32,
    glass: u32,
    metal: u32,
    reciprocal_exact_face: bool,
    exits_glass_enters_metal: bool,
}

// Deliberately non-Copy/non-Clone. The accepted request owns the incident
// segment, so an admitted packet cannot charge it via this API again.
struct IncidentSegment {
    capture_revision: u64,
    wavelength_nm: f32,
    occupied_medium: u32,
    travel_mm: f32,
    facing_cosine: f32,
    already_attenuated: bool,
}

struct Admitted {
    capture_revision: u64,
    wavelength_nm: f32,
    reflection_medium: u32,
    packet: [f32; 8],
}

fn between(x: f32, low: f32, high: f32) -> bool {
    x.is_finite() && (low..=high).contains(&x)
}

fn admit(
    w: ContactWitness,
    glass: DielectricBand,
    metal: MetalBand,
    chord: IncidentSegment,
) -> Result<Admitted, Refusal> {
    if w.interface_id == 0 || !w.reciprocal_exact_face || !w.exits_glass_enters_metal {
        return Err(Refusal::ContactNotCertified);
    }
    if w.capture_revision == 0
        || glass.capture_revision != w.capture_revision
        || metal.capture_revision != w.capture_revision
        || chord.capture_revision != w.capture_revision
    {
        return Err(Refusal::StaleSceneCapture);
    }
    if w.glass == 0
        || w.metal == 0
        || w.glass == w.metal
        || w.glass != glass.occurrence
        || w.metal != metal.occurrence
        || chord.occupied_medium != w.glass
    {
        return Err(Refusal::WrongMaterialOwnership);
    }
    if metal.closure != MetalClosure::SmoothBulk {
        return Err(Refusal::UnsupportedMaterial);
    }
    let OpticalData::ExplicitSynthetic {
        wavelength_nm,
        n,
        k,
    } = metal.optical
    else {
        return Err(Refusal::MissingAbsoluteConstants);
    };
    if !between(wavelength_nm, 360.0, 830.0)
        || glass.wavelength_nm != wavelength_nm
        || chord.wavelength_nm != wavelength_nm
    {
        return Err(Refusal::BandMismatch);
    }
    if !between(n, 1e-5, 1e3)
        || !between(k, 1e-5, 1e3)
        || !between(glass.ior, 1.0, 10.0)
        || !between(glass.sigma_per_mm, 0.0, 1e6)
    {
        return Err(Refusal::InvalidOptics);
    }
    if chord.already_attenuated {
        return Err(Refusal::PathAlreadyAttenuated);
    }
    if !between(chord.travel_mm, 0.0, 1e6)
        || !chord.facing_cosine.is_finite()
        || !(chord.facing_cosine > 0.0 && chord.facing_cosine <= 1.0)
    {
        return Err(Refusal::InvalidPath);
    }
    Ok(Admitted {
        capture_revision: w.capture_revision,
        wavelength_nm,
        reflection_medium: w.glass,
        packet: [
            glass.ior,
            n,
            k,
            chord.facing_cosine,
            glass.sigma_per_mm,
            chord.travel_mm,
            0.0,
            0.0,
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::Write,
        process::{Command, Stdio},
    };

    fn test_case() -> (ContactWitness, DielectricBand, MetalBand, IncidentSegment) {
        (
            ContactWitness {
                capture_revision: 71,
                interface_id: 42,
                glass: 4,
                metal: 7,
                reciprocal_exact_face: true,
                exits_glass_enters_metal: true,
            },
            DielectricBand {
                capture_revision: 71,
                occurrence: 4,
                wavelength_nm: 550.0,
                ior: 1.55,
                sigma_per_mm: 0.038,
            },
            MetalBand {
                capture_revision: 71,
                occurrence: 7,
                closure: MetalClosure::SmoothBulk,
                optical: OpticalData::ExplicitSynthetic {
                    wavelength_nm: 550.0,
                    n: 0.9,
                    k: 4.2,
                },
            },
            IncidentSegment {
                capture_revision: 71,
                wavelength_nm: 550.0,
                occupied_medium: 4,
                travel_mm: 12.0,
                facing_cosine: 1.,
                already_attenuated: false,
            },
        )
    }

    #[test]
    fn exact_source_branch_reflects_to_original_medium() {
        let (w, g, m, p) = test_case();
        let a = admit(w, g, m, p).unwrap();
        assert_eq!(a.reflection_medium, 4);
        assert_eq!(a.capture_revision, 71);
        assert_eq!(a.wavelength_nm, 550.0);
        assert_eq!(a.packet, [1.55, 0.9, 4.2, 1.0, 0.038, 12.0, 0.0, 0.0]);
    }

    #[test]
    fn refuse_bad_geometry_ownership_and_incidence() {
        let (mut w, g, m, p) = test_case();
        w.reciprocal_exact_face = false;
        assert_eq!(admit(w, g, m, p).err(), Some(Refusal::ContactNotCertified));
        let (mut w, g, m, p) = test_case();
        w.exits_glass_enters_metal = false;
        assert_eq!(admit(w, g, m, p).err(), Some(Refusal::ContactNotCertified));
        let (w, g, m, mut p) = test_case();
        p.occupied_medium = 0;
        assert_eq!(
            admit(w, g, m, p).err(),
            Some(Refusal::WrongMaterialOwnership)
        );
        let (w, g, mut m, p) = test_case();
        m.occurrence = 9;
        assert_eq!(
            admit(w, g, m, p).err(),
            Some(Refusal::WrongMaterialOwnership)
        );
        for cosine in [-0.5, -0.0, 0.0, 1.0001, f32::NAN] {
            let (w, g, m, mut p) = test_case();
            p.facing_cosine = cosine;
            assert_eq!(admit(w, g, m, p).err(), Some(Refusal::InvalidPath));
        }
    }

    #[test]
    fn refuse_missing_nk_mismatched_band_rough_and_double_beer() {
        let (w, g, mut m, p) = test_case();
        let source = OpticalData::AirF0([0.81, 0.72, 0.55]);
        let OpticalData::AirF0(rgb) = source else {
            panic!()
        };
        assert!(rgb.into_iter().all(|v| v > 0.0));
        m.optical = source;
        assert_eq!(
            admit(w, g, m, p).err(),
            Some(Refusal::MissingAbsoluteConstants)
        );
        let (w, g, mut m, p) = test_case();
        m.optical = OpticalData::ExplicitSynthetic {
            wavelength_nm: 580.0,
            n: 0.9,
            k: 4.2,
        };
        assert_eq!(admit(w, g, m, p).err(), Some(Refusal::BandMismatch));
        let (w, g, mut m, p) = test_case();
        m.optical = OpticalData::ExplicitSynthetic {
            wavelength_nm: 550.0,
            n: 0.9,
            k: 0.0,
        };
        assert_eq!(admit(w, g, m, p).err(), Some(Refusal::InvalidOptics));
        for closure in [MetalClosure::RoughBulk, MetalClosure::Coated] {
            let (w, g, mut m, p) = test_case();
            m.closure = closure;
            assert_eq!(admit(w, g, m, p).err(), Some(Refusal::UnsupportedMaterial));
        }
        let (w, g, m, mut p) = test_case();
        p.already_attenuated = true;
        assert_eq!(
            admit(w, g, m, p).err(),
            Some(Refusal::PathAlreadyAttenuated)
        );
    }

    #[test]
    fn refuse_mutually_agreeing_materials_for_wrong_path_band_or_stale_pose() {
        let (w, g, m, mut p) = test_case();
        p.wavelength_nm = 650.0;
        assert_eq!(admit(w, g, m, p).err(), Some(Refusal::BandMismatch));
        for authority in 0..4 {
            let (mut w, mut g, mut m, mut p) = test_case();
            match authority {
                0 => w.capture_revision = 72,
                1 => g.capture_revision = 72,
                2 => m.capture_revision = 72,
                _ => p.capture_revision = 72,
            }
            assert_eq!(admit(w, g, m, p).err(), Some(Refusal::StaleSceneCapture));
        }
    }

    #[test]
    fn admitted_packets_reach_software_vulkan_and_charge_beer_once() {
        let Some(executable) = std::env::var_os("PEN_TEST_CONDUCTOR_PROBE") else {
            eprintln!("optional Vulkan probe not requested");
            return;
        };
        let mut child = Command::new(executable)
            .env("PEN_TEST_REQUIRE_SOFTWARE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut expected = Vec::new();
        let mut inp = child.stdin.take().unwrap();
        for (band, distance) in [(550., 0.), (650., 2.), (550., 12.), (650., 34.)] {
            let (w, mut g, mut m, mut p) = test_case();
            p.travel_mm = distance;
            p.wavelength_nm = band;
            if band == 650.0 {
                g.wavelength_nm = band;
                g.ior = 1.48;
                g.sigma_per_mm = 0.021;
                m.optical = OpticalData::ExplicitSynthetic {
                    wavelength_nm: band,
                    n: 0.51,
                    k: 5.0,
                };
            }
            let bundle = admit(w, g, m, p).unwrap();
            assert_eq!(bundle.reflection_medium, 4);
            assert_eq!(bundle.capture_revision, 71);
            assert_eq!(bundle.wavelength_nm, band);
            let [ni, n, k, _, sigma, d, _, _] = bundle.packet.map(f64::from);
            let r = ((n - ni).powi(2) + k.powi(2)) / ((n + ni).powi(2) + k.powi(2));
            let beer = (-sigma * d).exp();
            expected.push([
                r,
                1. - r,
                r,
                1. - r,
                beer * r,
                beer * (1. - r),
                1. - beer,
                1.,
            ]);
            for v in bundle.packet {
                inp.write_all(&v.to_le_bytes()).unwrap();
            }
        }
        drop(inp);
        let got = child.wait_with_output().unwrap();
        assert!(
            got.status.success(),
            "{}",
            String::from_utf8_lossy(&got.stderr)
        );
        assert!(
            String::from_utf8_lossy(&got.stderr).contains("llvmpipe"),
            "wrong adapter"
        );
        assert_eq!(got.stdout.len(), 32 * expected.len());
        let mut maximum = 0.0f64;
        for (row, wanted) in got.stdout.chunks_exact(32).zip(expected) {
            for (p, w) in row.chunks_exact(4).zip(wanted) {
                let v = f64::from(f32::from_le_bytes(p.try_into().unwrap()));
                maximum = maximum.max((v - w).abs());
                assert!((v - w).abs() <= 3e-7, "expected {w}, got {v}");
            }
        }
        eprintln!("software Vulkan: 4 admitted packets, max analytic error {maximum:.9e}");
    }
}
