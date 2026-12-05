//! Identity of one frozen optical contact dispatch, without trusting a body index
//! from another capture. The full digest stays with the host; GPU wire tags
//! detect accidental stale/replayed packets, not hostile custom shader input.
use sha2::{Digest, Sha256};

const DOMAIN: &[u8] = b"Penumbra/optical-contact-capture/v1\0";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ContactCapture([u8; 32]);

impl ContactCapture {
    /// Call only after freezing the exact byte ranges. The launch identity
    /// must never be reused after replacing the job, even for the same shot.
    pub fn from_frozen_inputs(
        launch: [u8; 16],
        camera: &[u8],
        geometry: &[u8],
        hierarchy: &[u8],
        lighting: &[u8],
    ) -> Option<Self> {
        if launch == [0; 16] || camera.is_empty() || geometry.is_empty() || hierarchy.is_empty() {
            return None;
        }
        let mut h = Sha256::new();
        h.update(DOMAIN);
        h.update(launch);
        for bytes in [camera, geometry, hierarchy, lighting] {
            h.update(u64::try_from(bytes.len()).ok()?.to_le_bytes());
            h.update(bytes);
        }
        Some(Self(h.finalize().into()))
    }
    pub fn wire_words(self) -> [u32; 2] {
        let d = self.0;
        [
            u32::from_le_bytes([d[0], d[1], d[2], d[3]]),
            u32::from_le_bytes([d[4], d[5], d[6], d[7]]),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capture_changes_with_every_input_and_not_just_with_the_camera_epoch() {
        let one = [1; 16];
        let two = [2; 16];
        let a = ContactCapture::from_frozen_inputs(one, b"cam", b"geom", b"bvh", b"rig").unwrap();
        for b in [
            ContactCapture::from_frozen_inputs(two, b"cam", b"geom", b"bvh", b"rig"),
            ContactCapture::from_frozen_inputs(one, b"cam2", b"geom", b"bvh", b"rig"),
            ContactCapture::from_frozen_inputs(one, b"cam", b"geom2", b"bvh", b"rig"),
            ContactCapture::from_frozen_inputs(one, b"cam", b"geom", b"bvh2", b"rig"),
            ContactCapture::from_frozen_inputs(one, b"cam", b"geom", b"bvh", b"rig2"),
            ContactCapture::from_frozen_inputs(one, b"camg", b"eom", b"bvh", b"rig"),
        ] {
            let b = b.unwrap();
            assert_ne!(a, b);
            assert_ne!(a.wire_words(), b.wire_words());
        }
        assert!(ContactCapture::from_frozen_inputs([0; 16], b"cam", b"geo", b"bvh", b"").is_none());
    }
}

// The kernel's Camera.dims.w ABI, shared by the audit and queue.write_buffer.
pub(super) const SAMPLE_ORDINAL_OFFSET: u64 = 124;
pub(super) const FILM_WINDOW_OFFSET: usize = 144 + super::OPTICAL_VOLUME_CAP * 144;
use solidcraft_render::job::ExecutionIdentity;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

/// Latest completed pass of an explicitly instrumented tiled host. The full
/// digest remains on the host. This is diagnostic, not transport admission.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CompletedTileCapture {
    pub identity: ExecutionIdentity,
    pub ordinal: u32,
    /// Full sampled width and height, then the tile's sampled x and y.
    pub film_window: [u32; 4],
    pub capture: ContactCapture,
}

#[derive(Clone, Default)]
pub struct TileCaptureAudit(Arc<Mutex<Option<CompletedTileCapture>>>);
impl TileCaptureAudit {
    pub fn latest(&self) -> Option<CompletedTileCapture> {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

pub(super) struct TileCapture {
    audit: TileCaptureAudit,
    identity: ExecutionIdentity,
    frozen_scene: Sha256,
    tile: Sha256,
    film_window: [u32; 4],
}
impl TileCapture {
    pub(super) fn new(
        (audit, identity): (TileCaptureAudit, ExecutionIdentity),
        static_buffers: [&[u8]; 3],
        textures: Option<&[u8]>,
        environment: Option<&[u8]>,
        camera: &[u8],
    ) -> super::core::Result<Self> {
        static NEXT_LAUNCH: AtomicU64 = AtomicU64::new(1);
        let serial = next_launch(&NEXT_LAUNCH)?;
        let mut frozen_scene = Sha256::new();
        frozen_scene.update(b"Penumbra/native-tiled-contact/v1\0");
        for v in [
            serial,
            identity.job.session,
            identity.job.serial,
            identity.job.generation,
            identity.scene_generation,
        ] {
            frozen_scene.update(v.to_le_bytes());
        }
        bind_static_buffers(&mut frozen_scene, static_buffers, textures, environment);
        let tile = frozen_scene.clone();
        let mut result = Self {
            audit,
            identity,
            frozen_scene,
            tile,
            film_window: [0; 4],
        };
        result.set_camera(camera)?;
        Ok(result)
    }

    pub(super) fn set_camera(&mut self, camera: &[u8]) -> super::core::Result<()> {
        let offset = SAMPLE_ORDINAL_OFFSET as usize;
        let before = camera
            .get(..offset)
            .ok_or("truncated capture camera prefix")?;
        let after = camera
            .get(offset + 4..)
            .ok_or("truncated capture camera suffix")?;
        let mut tile = self.frozen_scene.clone();
        tile.update((camera.len() as u64).to_le_bytes());
        tile.update(before);
        tile.update(after);
        let window = camera
            .get(FILM_WINDOW_OFFSET..FILM_WINDOW_OFFSET + 16)
            .ok_or("truncated capture film window")?;
        self.film_window = std::array::from_fn(|i| {
            let at = i * 4;
            u32::from_le_bytes([window[at], window[at + 1], window[at + 2], window[at + 3]])
        });
        self.tile = tile;
        Ok(())
    }

    pub(super) fn complete(&self, ordinal: u32) {
        let mut digest = self.tile.clone();
        // Queue::write_buffer overwrites this field immediately before dispatch.
        digest.update(ordinal.to_le_bytes());
        let proof = CompletedTileCapture {
            identity: self.identity,
            ordinal,
            film_window: self.film_window,
            capture: ContactCapture(digest.finalize().into()),
        };
        *self
            .audit
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(proof);
    }
}

fn next_launch(counter: &AtomicU64) -> super::core::Result<u64> {
    let mut current = counter.load(Ordering::Relaxed);
    loop {
        let next = current
            .checked_add(1)
            .ok_or("Penumbra capture identities exhausted")?;
        match counter.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(serial) => return Ok(serial),
            Err(actual) => current = actual,
        }
    }
}

fn bind_static_buffers(
    hash: &mut Sha256,
    static_buffers: [&[u8]; 3],
    textures: Option<&[u8]>,
    environment: Option<&[u8]>,
) {
    // Fixed order: triangles, nodes, finite lamps. Include optional presence
    // explicitly, so an absent resource cannot alias an empty one.
    for bytes in static_buffers {
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    }
    for optional in [textures, environment] {
        hash.update([u8::from(optional.is_some())]);
        if let Some(bytes) = optional {
            hash.update((bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
        }
    }
}

#[cfg(test)]
mod tiled_tests {
    use super::*;
    use solidcraft_render::job::JobId;

    #[test]
    fn native_resources_bind_without_length_or_optional_slot_aliases() {
        let hash = |static_buffers, textures, hdr| {
            let mut prefix = Sha256::new();
            bind_static_buffers(&mut prefix, static_buffers, textures, hdr);
            prefix.finalize()
        };
        let expected = hash([b"tri", b"bvh", b"lamps"], None, None);
        for changed in [
            hash([b"tris", b"bvh", b"lamps"], None, None),
            hash([b"tri", b"bvhl", b"amps"], None, None),
            hash([b"tri", b"bvh", b"Lamps"], None, None),
            hash([b"tri", b"bvh", b"lamps"], Some(b""), None),
            hash([b"tri", b"bvh", b"lamps"], None, Some(b"")),
        ] {
            assert_ne!(expected, changed);
        }
        assert_ne!(
            hash([b"tri", b"bvh", b"lamps"], Some(b"pixels"), None),
            hash([b"tri", b"bvh", b"lamps"], None, Some(b"pixels"))
        );
    }

    #[test]
    fn overwritten_ordinal_is_canonical_but_each_pass_and_tile_is_distinct() {
        let audit = TileCaptureAudit::default();
        let identity = ExecutionIdentity {
            job: JobId {
                session: 9,
                serial: 1,
                generation: 3,
            },
            scene_generation: 59,
        };
        let mut camera = vec![0; FILM_WINDOW_OFFSET + 16];
        let mut capture = TileCapture::new(
            (audit.clone(), identity),
            [b"tri", b"bvh", b"lamps"],
            None,
            None,
            &camera,
        )
        .unwrap();
        assert!(audit.latest().is_none());
        capture.complete(0);
        let first = audit.latest().unwrap();
        camera[SAMPLE_ORDINAL_OFFSET as usize] = 45;
        capture.set_camera(&camera).unwrap();
        capture.complete(0);
        assert_eq!(
            first,
            audit.latest().unwrap(),
            "the uploaded ordinal was overwritten"
        );
        capture.complete(1);
        assert_ne!(first.capture, audit.latest().unwrap().capture);
        camera[FILM_WINDOW_OFFSET + 8..FILM_WINDOW_OFFSET + 12]
            .copy_from_slice(&512_u32.to_le_bytes());
        capture.set_camera(&camera).unwrap();
        capture.complete(0);
        let second = audit.latest().unwrap();
        assert_ne!(first.capture, second.capture);
        assert_eq!(second.film_window[2], 512);
        assert!(capture.set_camera(&camera[..FILM_WINDOW_OFFSET]).is_err());
        capture.complete(0);
        assert_eq!(
            audit.latest().unwrap(),
            second,
            "truncated input changed the retained capture"
        );
    }

    #[test]
    fn launch_identity_cannot_wrap() {
        let counter = AtomicU64::new(u64::MAX - 1);
        assert_eq!(next_launch(&counter).unwrap(), u64::MAX - 1);
        assert!(next_launch(&counter).is_err());
        assert!(next_launch(&counter).is_err());
    }
}
