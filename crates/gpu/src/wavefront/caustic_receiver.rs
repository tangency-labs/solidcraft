//! Experimental external optical pass feeding a certified matte CAD receiver.
//! Only the named canonical fixture may consume this texture. The two optical
//! stages still run outside ImageHost; no scene light is replaced or inferred.
use super::{ImageRequest, JobOptions, ProductScene, Result, bounded, core, invalid, scene_error};
use cad_geom::mesh_qualification::{Axis3, BoxCertificateError, certify_box_front};
use sha2::{Digest, Sha256};
use solidcraft_render::ProductMesh;

pub(super) const CENTRE_X: f64 = 14.34129;
pub(super) const SIDE: f64 = 0.42;
const THICKNESS: f64 = 0.20;
const NX: usize = 128;
const NAME: &str = "Penumbra receiver";
const TOLERANCE: f64 = 2e-6;
const OPUS_CENTRE: [f64; 3] = [58.0, -18.0, 104.0];
const OPUS_SIDE: f64 = 128.0;
const OPUS_NAME: &str = "Opus rotor directional receiver";
#[derive(Clone, Copy)]
enum Screen {
    LegacyX,
    OpusRotorY,
    OpusPairedY { geometry: &'static str },
}

pub(super) struct Fixture {
    flux_watts: Box<[f32]>,
    screen: Screen,
    adaptive: Option<(u32, std::sync::Arc<[u8]>)>,
}

/// The held-out budget certifies this exact pinhole camera, not just its
/// scalar orbit settings: pixel indices also depend on roll and view frame.
fn adaptive_pilot_camera(step: u32) -> Option<solidcraft_viewport::Camera> {
    let pose = match step {
        0 => 0.0,
        6 => 1.0,
        18 => -1.0,
        _ => return None,
    };
    Some(solidcraft_viewport::Camera {
        target: super::Vec3::new(58.0, -35.0, 104.0),
        yaw: 0.30 + pose * 0.10,
        pitch: 0.15 - pose * 0.045,
        roll: 0.0,
        distance: 230.0,
        fov: 0.65,
        up: solidcraft_viewport::UpAxis::Z,
        frame: None,
        shift: [0.0; 2],
    })
}

impl Fixture {
    pub(super) fn new(flux_watts: Vec<f32>) -> Result<Self> {
        Self::from_flux(flux_watts, Screen::LegacyX)
    }
    pub(super) fn opus_rotor(flux_watts: Vec<f32>) -> Result<Self> {
        Self::from_flux(flux_watts, Screen::OpusRotorY)
    }
    pub(super) fn opus_paired(flux_watts: Vec<f32>, step: u32) -> Result<Self> {
        let mut digest = Sha256::new();
        for v in &flux_watts {
            digest.update(v.to_le_bytes());
        }
        let hash = format!("{:x}", digest.finalize());
        // These hashes bind the independently computed fixture to each solved CAD pose.
        let (geometry, approved) = match step {
            0 => (
                "9ca93f1bd3dec75c38bd69b5fd210262543dd912b505c69f161f787af91b6fbf",
                [
                    "3c7eff41536baddd4812b92ad67dbe4f8a13df3b3cbfb89248466555e57fc76b",
                    "770ff39ce516abafbd057f508df6f67846d901d64d068d7e009856b3ecc1b30d",
                    "da90849524573c669b97628e6ddbdc72660944771f3445e96eb03c6afeb59c2b",
                    "0dc6a3ae227bb2390f6699adad0de23717f60405465db0b7c9ac923f8408d0c3",
                ],
            ),
            2 => (
                "20daf1dd26084f4e89643f10a49b1505ef81c9224a7166ac8e79538241cfe4eb",
                [
                    "19922bfdae46c75de171691e0ef80d688eb6339fbff31277cd9d991efdb7a164",
                    "9e01221f2781e090d17bd839092d3c8a3a0fe6e783cf18d144afeabe534efab8",
                    "906e0dd1d1b811ab2c6d65d5321455a05d35bc9ed742e35c94fcd98d2f19279a",
                    "d7b7885170e94ba2d6534b7651f2044555404d7446062e0694a5c69dee4fb28d",
                ],
            ),
            4 => (
                "ed65fd5e47c4bae74db0724d8215f81430dd3aa3beff617a34be131c21b73a6b",
                [
                    "fd9391d15cc8c079e819bfb0fdad17be0ffbc246201de6beeb5a5f7e77d9bbbe",
                    "abd1b43944b5a819ee236c132e4bfb58dab631d0c4ee34b871df815645e9ea4e",
                    "145111458d217f890a7a3da5891aacc902a96b2d0c4f16d93ca8d8ab02edfd46",
                    "8b65f80abf3f5c3680ce7917dda7839ea2957fe81eaf33410e53144ed214d5e6",
                ],
            ),
            6 => (
                "d40148871912cb563184e78ce5caeaf18da17b782bddd10746de56229423665a",
                [
                    "67f8e99bb64bd64d46482702493eb48632cf3d114c53f1fd6aeffa84ac4695d2",
                    "fc3b7b3e24cf45b3f13a4dacad4a70e822042a6afcf9630d0d70d3d9cdc130df",
                    "8ee91e8982c4811596432ef59c8190931f13695d856c1071dc8086b11fcab27e",
                    "b9b0336f272f6e63da18d831cdb5d3eb42173c2c9b40e5dfc23eb5c55e2565a3",
                ],
            ),
            8 => (
                "05749e72f4f63dc3215f451f280688cf2156e5edae5f295f6007f790444f4907",
                [
                    "312d18d55999b298d22cc1245ce7d5179ec3e21abfd4a106101d07066fb7dc6c",
                    "124ea8ac3a983e41bb50412259199357d6ae5bfd028fbad5ada6c615538a6c91",
                    "019033170a18e68323b375ded31b5bb90ccf9476765574462efd430b5a153b7b",
                    "b19ff537cf9e34804d2c3b2c22d77c295812cc23a27e13663730110f452a37e0",
                ],
            ),
            10 => (
                "25edc2b72446f166f97c5c119b497be60ade289c93a43ed2dd7d78d91eecb06c",
                [
                    "c1c499b707d261f9138b939959e2ad8ab1edb5ac784d5eb4319934fbd2d75ee9",
                    "bfb6cc8d8c1c10b1cdc1cc8cc399cada09d732aed663230bddfac07c03baf945",
                    "c97f5ef9cac0574f71baecc861f2e03cdc04ca7c68558b0c9f7dd8318df3d1a2",
                    "9ed184b483e68aa045197127501ef4a363ebde2e624b36ab7ca43d0f246efa7e",
                ],
            ),
            12 => (
                "966608cff5618b50d2d7fa24beea0eb47dd729831a3c662f9a73d1750fa1732e",
                [
                    "eb3b8158028468d10451e1b5b2fe94b22728feb17329a91a16cf97df6bb81130",
                    "c6c177faaa1d6a6f2f9c59d9956fd847a373cedcc400071218cb2f1696e5e1e0",
                    "d807e510e9b10404cb460c17c0fa60a8734db2e29bdf88c2b1a13eb107cedfc1",
                    "dd7564ad59860bbc3da2bdcf8a95db82ec1322ab3296f6953ed7bfa63a2d512d",
                ],
            ),
            14 => (
                "25edc2b72446f166f97c5c119b497be60ade289c93a43ed2dd7d78d91eecb06c",
                [
                    "c1c499b707d261f9138b939959e2ad8ab1edb5ac784d5eb4319934fbd2d75ee9",
                    "bfb6cc8d8c1c10b1cdc1cc8cc399cada09d732aed663230bddfac07c03baf945",
                    "c97f5ef9cac0574f71baecc861f2e03cdc04ca7c68558b0c9f7dd8318df3d1a2",
                    "9ed184b483e68aa045197127501ef4a363ebde2e624b36ab7ca43d0f246efa7e",
                ],
            ),
            16 => (
                "05749e72f4f63dc3215f451f280688cf2156e5edae5f295f6007f790444f4907",
                [
                    "312d18d55999b298d22cc1245ce7d5179ec3e21abfd4a106101d07066fb7dc6c",
                    "124ea8ac3a983e41bb50412259199357d6ae5bfd028fbad5ada6c615538a6c91",
                    "019033170a18e68323b375ded31b5bb90ccf9476765574462efd430b5a153b7b",
                    "b19ff537cf9e34804d2c3b2c22d77c295812cc23a27e13663730110f452a37e0",
                ],
            ),
            18 => (
                "d40148871912cb563184e78ce5caeaf18da17b782bddd10746de56229423665a",
                [
                    "67f8e99bb64bd64d46482702493eb48632cf3d114c53f1fd6aeffa84ac4695d2",
                    "fc3b7b3e24cf45b3f13a4dacad4a70e822042a6afcf9630d0d70d3d9cdc130df",
                    "8ee91e8982c4811596432ef59c8190931f13695d856c1071dc8086b11fcab27e",
                    "b9b0336f272f6e63da18d831cdb5d3eb42173c2c9b40e5dfc23eb5c55e2565a3",
                ],
            ),
            20 => (
                "ed65fd5e47c4bae74db0724d8215f81430dd3aa3beff617a34be131c21b73a6b",
                [
                    "fd9391d15cc8c079e819bfb0fdad17be0ffbc246201de6beeb5a5f7e77d9bbbe",
                    "abd1b43944b5a819ee236c132e4bfb58dab631d0c4ee34b871df815645e9ea4e",
                    "145111458d217f890a7a3da5891aacc902a96b2d0c4f16d93ca8d8ab02edfd46",
                    "8b65f80abf3f5c3680ce7917dda7839ea2957fe81eaf33410e53144ed214d5e6",
                ],
            ),
            22 => (
                "20daf1dd26084f4e89643f10a49b1505ef81c9224a7166ac8e79538241cfe4eb",
                [
                    "19922bfdae46c75de171691e0ef80d688eb6339fbff31277cd9d991efdb7a164",
                    "9e01221f2781e090d17bd839092d3c8a3a0fe6e783cf18d144afeabe534efab8",
                    "906e0dd1d1b811ab2c6d65d5321455a05d35bc9ed742e35c94fcd98d2f19279a",
                    "d7b7885170e94ba2d6534b7651f2044555404d7446062e0694a5c69dee4fb28d",
                ],
            ),
            24 => (
                "9ca93f1bd3dec75c38bd69b5fd210262543dd912b505c69f161f787af91b6fbf",
                [
                    "3c7eff41536baddd4812b92ad67dbe4f8a13df3b3cbfb89248466555e57fc76b",
                    "770ff39ce516abafbd057f508df6f67846d901d64d068d7e009856b3ecc1b30d",
                    "da90849524573c669b97628e6ddbdc72660944771f3445e96eb03c6afeb59c2b",
                    "0dc6a3ae227bb2390f6699adad0de23717f60405465db0b7c9ac923f8408d0c3",
                ],
            ),
            _ => return Err(invalid("paired Opus fixture does not certify this motion step")),
        };
        if !approved.contains(&hash.as_str()) && !(flux_watts.len() == NX * NX && flux_watts.iter().all(|v| v.to_bits() == 0)) {
            return Err(invalid("paired Opus fixture requires an unchanged certified flux map"));
        }
        Self::from_flux(flux_watts, Screen::OpusPairedY { geometry })
    }

    pub(super) fn opus_moving_light(flux_watts: Vec<f32>, yaw_deg: i8) -> Result<Self> {
        // This fixture owns an independent one-watt beam, at a frozen
        // certified rotor pose. A keyframe is admissible only with its own map.
        let approved = match yaw_deg {
            -6 => [
                "b26701e08da18f22f0e9e2d6db4f9f0a03ced828ee864ff981cad6b52b7e475d",
                "9c97a5db9b910265ab568afa409155d320121b3e4e85ac53b46c3f9019652afd",
            ],
            -3 => [
                "6ab30f85c970c1def0ea70c32b1887d26780cb89a0b31c141de9f4feafc146e2",
                "f27e3d30bfc1380cf5b309886d69836447a42408e83f082edf14c9ccc0ea8e2a",
            ],
            0 => [
                "eb3b8158028468d10451e1b5b2fe94b22728feb17329a91a16cf97df6bb81130",
                "dd7564ad59860bbc3da2bdcf8a95db82ec1322ab3296f6953ed7bfa63a2d512d",
            ],
            3 => [
                "33a93cc9f6398091c733f588bb2618c40536edfa7bdc354f8130acf348a311cd",
                "fe35c751a9b5f8523bfc09f5312948323c74a1ada63ca36452ab5b08b35b5a16",
            ],
            6 => [
                "e2ffdc6254375958f0b5a9ccfd09127166975829a3f32ea6808e2bfaa3e707e2",
                "fb5bc1fd3ae2e440bc0d1a130577485af05cc2669f3bece0829563b19312d45a",
            ],
            _ => return Err(invalid("paired Opus fixture does not certify this beam angle")),
        };
        let mut digest = Sha256::new();
        for v in &flux_watts {
            digest.update(v.to_le_bytes());
        }
        let hash = format!("{:x}", digest.finalize());
        if !approved.contains(&hash.as_str()) {
            return Err(invalid("paired Opus fixture requires the flux map for this beam angle"));
        }
        Self::from_flux(flux_watts, Screen::OpusPairedY { geometry: "966608cff5618b50d2d7fa24beea0eb47dd729831a3c662f9a73d1750fa1732e" })
    }

    pub(super) fn opus_combined_motion(flux_watts: Vec<f32>, step: u32, yaw_deg: i8) -> Result<Self> {
        // Genuine authored poses combined with independently re-traced beams.
        let (geometry, approved) = match (step, yaw_deg) {
            (0, 0) => (
                "9ca93f1bd3dec75c38bd69b5fd210262543dd912b505c69f161f787af91b6fbf",
                [
                    "3c7eff41536baddd4812b92ad67dbe4f8a13df3b3cbfb89248466555e57fc76b",
                    "0dc6a3ae227bb2390f6699adad0de23717f60405465db0b7c9ac923f8408d0c3",
                ],
            ),
            (6, 6) => (
                "d40148871912cb563184e78ce5caeaf18da17b782bddd10746de56229423665a",
                [
                    "a5eb9eed32140f80868c73fe730c4a017e464ce7c3064723389850a220000562",
                    "5cbf7e5e89276c8aff89de721fbb0d44fc8bd394973b2dd454959e6f3fccb2ee",
                ],
            ),
            (12, 0) => (
                "966608cff5618b50d2d7fa24beea0eb47dd729831a3c662f9a73d1750fa1732e",
                [
                    "eb3b8158028468d10451e1b5b2fe94b22728feb17329a91a16cf97df6bb81130",
                    "dd7564ad59860bbc3da2bdcf8a95db82ec1322ab3296f6953ed7bfa63a2d512d",
                ],
            ),
            (18, -6) => (
                "d40148871912cb563184e78ce5caeaf18da17b782bddd10746de56229423665a",
                [
                    "710aab5f55d3dcfa01a141678b88d7d195a7e2878e0bb4cafc88e3b2bbe022a5",
                    "d2665648e50a62020abfe6e85eb3d0c1b0523e0db0087c4a76ffa041edd13e11",
                ],
            ),
            (24, 0) => (
                "9ca93f1bd3dec75c38bd69b5fd210262543dd912b505c69f161f787af91b6fbf",
                [
                    "3c7eff41536baddd4812b92ad67dbe4f8a13df3b3cbfb89248466555e57fc76b",
                    "0dc6a3ae227bb2390f6699adad0de23717f60405465db0b7c9ac923f8408d0c3",
                ],
            ),
            _ => return Err(invalid("combined Opus fixture does not certify this pose and beam")),
        };
        let mut digest = Sha256::new();
        for v in &flux_watts {
            digest.update(v.to_le_bytes());
        }
        let hash = format!("{:x}", digest.finalize());
        if !approved.contains(&hash.as_str()) {
            return Err(invalid("combined Opus fixture requires the flux map for this pose and beam"));
        }
        Self::from_flux(flux_watts, Screen::OpusPairedY { geometry })
    }

    pub(super) fn opus_adaptive(flux: Vec<f32>, step: u32, yaw: i8, budget: Vec<u8>) -> Result<Self> {
        let expected = match step {
            0 => "e85de54b99dc2e7f53a19a86739ff250920dda68b417161f8587fc2f15904ea2",
            6 => "bbbd9e711effc53842a1d0de358d082bebe657bad0842d9da49719303b9f47a2",
            18 => "12f5318121397b6f7ddd7011effc52a0bbdb6ef5b6816f33c8cfd4f130651cf0",
            _ => return Err(invalid("adaptive fixture does not certify this motion step")),
        };
        let mut digest = Sha256::new();
        digest.update(&budget);
        if format!("{:x}", digest.finalize()) != expected
            || budget.len() != 408 * 312
            || budget.iter().any(|&v| v != 24 && v != 96)
            || budget.iter().map(|&v| usize::from(v)).sum::<usize>() != 48 * budget.len()
        {
            return Err(invalid("adaptive fixture requires an unchanged held-out production budget"));
        }
        let mut s = Self::opus_combined_motion(flux, step, yaw)?;
        s.adaptive = Some((step, budget.into()));
        Ok(s)
    }

    pub(super) fn adaptive(&self) -> Option<std::sync::Arc<[u8]>> {
        self.adaptive.as_ref().map(|(_, b)| b.clone())
    }

    pub(super) fn allows_glass(&self) -> bool {
        matches!(self.screen, Screen::OpusPairedY { .. })
    }

    fn from_flux(flux_watts: Vec<f32>, screen: Screen) -> Result<Self> {
        if flux_watts.len() != NX * NX
            || flux_watts.iter().any(|f| !f.is_finite() || !(0.0..=1.0).contains(f))
            || flux_watts.iter().map(|&x| f64::from(x)).sum::<f64>() > if !matches!(screen, Screen::LegacyX) { 1.0 + 1e-8 } else { 1.0 }
        {
            return Err(invalid("optical fixture requires a 128×128 photon flux map bounded by 1 watt"));
        }
        Ok(Self { flux_watts: flux_watts.into_boxed_slice(), screen, adaptive: None })
    }

    pub(super) fn validate(&self, scene: &ProductScene, request: &ImageRequest, opts: JobOptions) -> Result<()> {
        if let Some((step, _)) = &self.adaptive
            && (request.width != 408
                || request.height != 312
                || opts.samples != 96
                || ![587, 1091].contains(&opts.seed)
                || opts.lens.is_some()
                || adaptive_pilot_camera(*step) != Some(request.camera))
        {
            return Err(invalid("adaptive fixture requires its exact pilot camera and a disjoint production seed"));
        }
        let opus = !matches!(self.screen, Screen::LegacyX);
        if opus
            && !opts.lighting.is_some_and(|l| {
                l.environment == [0.; 3]
                    && l.sun.is_none()
                    && l.punctual_lights.is_empty()
                    && l.area_lights.iter().next().is_none()
                    && l.directional_lights.is_empty()
            })
        {
            return Err(invalid("Opus directional receiver owns all lighting; camera lights must be explicitly empty"));
        }
        let body = match (self.screen, scene.meshes.as_slice()) {
            (Screen::OpusPairedY { geometry }, [receiver, rotor]) => {
                let t = solidcraft_render::transmission::Transmission::new(super::Vec3::new(0.0008, 0.0008, 0.0008), None)
                    .map_err(|e| scene_error(format!("invalid calibrated rotor transmission: {e}")))?;
                let surface = solidcraft_viewport::surface::OpaqueSurface::new(super::Vec3::new(0., 0., 0.), 0., 0.5, 1.52)
                    .map_err(|e| scene_error(format!("invalid calibrated rotor surface: {e}")))?;
                if rotor.name != "Rotor - twelve facet convex glass"
                    || rotor.opacity != 1.0
                    || rotor.surface != Some(surface)
                    || rotor.transmission != Some(t)
                    || !rotor.faces.is_empty()
                    || rotor.mesh.positions.len() != 360
                    || rotor.mesh.triangle_indices().len() != 120
                    || receiver.color != [255; 3]
                {
                    return Err(scene_error("paired Opus fixture requires the calibrated rotor and white receiver"));
                }
                // Compare exact GPU-coordinate values against the independent
                // photon input, including triangle order and winding.
                let mut digest = Sha256::new();
                for p in &rotor.mesh.positions {
                    for v in [p.x, p.y, p.z] {
                        digest.update((v as f32).to_le_bytes());
                    }
                }
                for tri in rotor.mesh.triangle_indices() {
                    for i in tri {
                        digest.update(i.to_le_bytes());
                    }
                }
                let fingerprint = format!("{:x}", digest.finalize());
                if fingerprint != geometry {
                    return Err(scene_error("paired Opus rotor no longer matches flux geometry"));
                }
                receiver
            }
            (Screen::LegacyX | Screen::OpusRotorY, [receiver]) => receiver,
            _ => return Err(scene_error("optical fixture does not admit these CAD bodies")),
        };
        if body.name != if opus { OPUS_NAME } else { NAME }
            || body.opacity != 1.0
            || body.surface.is_some()
            || body.transmission.is_some()
            || !body.faces.is_empty()
            || body.mesh.positions.is_empty()
            || body.mesh.triangle_indices().len() != 12
            || if opus { request.camera.eye().y >= OPUS_CENTRE[1] } else { request.camera.eye().x >= CENTRE_X }
        {
            return Err(scene_error("optical fixture requires its single matte receiver and a front-side camera"));
        }
        self.front_triangles(body).map(|_| ())
    }

    fn front_triangles(&self, body: &ProductMesh) -> Result<[usize; 2]> {
        let opus = !matches!(self.screen, Screen::LegacyX);
        // Check the Cartesian box corners and all six literal, outward,
        // two-triangle faces, including orientation and diagonal coverage.
        let (min, max) = if opus {
            (
                [OPUS_CENTRE[0] - OPUS_SIDE / 2.0, OPUS_CENTRE[1], OPUS_CENTRE[2] - OPUS_SIDE / 2.0],
                [OPUS_CENTRE[0] + OPUS_SIDE / 2.0, OPUS_CENTRE[1] + THICKNESS, OPUS_CENTRE[2] + OPUS_SIDE / 2.0],
            )
        } else {
            ([CENTRE_X, -SIDE / 2.0, -SIDE / 2.0], [CENTRE_X + THICKNESS, SIDE / 2.0, SIDE / 2.0])
        };
        let front = if opus { Axis3::Y } else { Axis3::X };
        certify_box_front(body.mesh.positions.iter().map(|p| [p.x, p.y, p.z]), body.mesh.triangle_indices(), min, max, TOLERANCE, front).map_err(
            |error| {
                scene_error(match error {
                    BoxCertificateError::InvalidBounds | BoxCertificateError::InvalidCorner => {
                        "optical fixture receiver moved or is not the certified box"
                    }
                    BoxCertificateError::InvalidIndex => "invalid receiver triangle",
                    BoxCertificateError::DegenerateTriangle => "degenerate receiver triangle",
                    BoxCertificateError::NonFaceTriangle => "receiver triangle is not a certified box face",
                    BoxCertificateError::InwardFace => "receiver has an inward-oriented face",
                    BoxCertificateError::IncompleteFace => "receiver box face is incomplete",
                    BoxCertificateError::NotDiagonal => "receiver face triangles do not share a diagonal",
                })
            },
        )
    }

    pub(super) fn mark_front_triangles(&self, scene: &ProductScene, triangles: &mut [core::Triangle]) -> Result<()> {
        // Admission establishes that the receiver is the first body. Lowering
        // preserves submitted triangle order before the BVH permutes records.
        let receiver = scene.meshes.first().ok_or_else(|| scene_error("missing optical fixture receiver"))?;
        let front = self.front_triangles(receiver)?;
        for index in front {
            let triangle = triangles.get_mut(index).ok_or_else(|| scene_error("missing lowered optical receiver front triangle"))?;
            if triangle.occurrence != 1 {
                return Err(scene_error("lowered optical receiver front triangle belongs to another body"));
            }
            triangle.caustic_receiver_front = true;
        }
        Ok(())
    }

    pub(super) fn pack(&self, request: &ImageRequest) -> Result<Vec<u8>> {
        let (p, signed_side) = match self.screen {
            Screen::LegacyX => ([CENTRE_X, 0.0, 0.0], SIDE),
            Screen::OpusRotorY | Screen::OpusPairedY { .. } => (OPUS_CENTRE, -OPUS_SIDE),
        };
        let delta = bounded(super::Vec3::new(p[0], p[1], p[2]) - request.camera.target)?;
        let mut bytes = Vec::with_capacity(16 + 4 * NX * NX);
        core::vec4(&mut bytes, delta, signed_side as f32);
        let area = (signed_side / NX as f64).powi(2);
        // Keep BRDF factor and material application at the camera hit. Only
        // scalar irradiance is stored here, no pixel-space overlay is applied.
        for f in &self.flux_watts {
            bytes.extend_from_slice(&((f64::from(*f) / area) as f32).to_le_bytes());
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_viewport::{UpAxis, ViewFrame};

    #[test]
    fn adaptive_budget_is_bound_to_the_complete_camera() {
        for (step, pose) in [(0, 0.0), (6, 1.0), (18, -1.0)] {
            // Same serialized orbit and default axes as the certified pilot.
            let expected = serde_json::from_value(serde_json::json!({
                "target": [58.0, -35.0, 104.0],
                "yaw": 0.30 + pose * 0.10, "pitch": 0.15 - pose * 0.045,
                "distance": 230.0, "fov": 0.65,
            }))
            .unwrap();
            assert_eq!(adaptive_pilot_camera(step), Some(expected));

            let rolled = solidcraft_viewport::Camera { roll: std::f64::consts::PI, ..expected };
            let y_up = solidcraft_viewport::Camera { up: UpAxis::Y, ..expected };
            let framed = solidcraft_viewport::Camera { frame: ViewFrame::new(crate::wavefront::Vec3::X, crate::wavefront::Vec3::Z), ..expected };
            for moved in [rolled, y_up, framed] {
                assert_ne!(moved.basis(), expected.basis());
                assert_ne!(adaptive_pilot_camera(step), Some(moved));
            }
        }
        assert_eq!(adaptive_pilot_camera(12), None);
    }
}
