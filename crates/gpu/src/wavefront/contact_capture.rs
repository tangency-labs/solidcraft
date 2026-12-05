//! Identity of one frozen optical contact dispatch, without trusting a body index
//! from another capture. The full digest stays with the host; GPU wire tags
//! detect accidental stale/replayed packets, not hostile custom shader input.
use sha2::{Digest, Sha256};

const DOMAIN: &[u8] = b"Penumbra/optical-contact-capture/v1\0";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ContactCapture([u8; 32]);

impl ContactCapture {
    #[doc(hidden)]
    pub const fn from_digest(digest: [u8; 32]) -> Self {
        Self(digest)
    }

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
        Some(Self::from_digest(h.finalize().into()))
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
