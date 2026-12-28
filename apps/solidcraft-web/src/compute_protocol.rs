//! Private wire for the browser Form CAD worker.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use solidcraft_engine::forms_prototype::BrowserTransform;
use solidcraft_engine::forms_prototype::validation::BrowserCheck;
#[cfg(target_arch = "wasm32")]
use solidcraft_ui_egui::forms_prototype::BrowserPreview;
#[cfg(target_arch = "wasm32")]
use solidcraft_ui_egui::preview::BrowserGearPreview;

pub mod mesh_wire;

const MAGIC: &[u8; 4] = b"SCF1";
const HEADER: usize = 13;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ready,
    Check,
    Checked,
    Failed,
    Preview,
    Previewed,
    Transform,
    Transformed,
    Mesh,
    Meshed,
    /// History commands to evaluate ahead of the page ([`solidcraft_engine::browser_ahead`]).
    Ahead,
    Aheaded,
    Gear,
    GearPreviewed,
    Motion,
    Simulated,
}
impl Kind {
    fn byte(self) -> u8 {
        match self {
            Self::Ready => 0,
            Self::Check => 1,
            Self::Checked => 2,
            Self::Failed => 3,
            Self::Preview => 4,
            Self::Previewed => 5,
            Self::Transform => 6,
            Self::Transformed => 7,
            Self::Mesh => 8,
            Self::Meshed => 9,
            Self::Ahead => 10,
            Self::Aheaded => 11,
            Self::Gear => 12,
            Self::GearPreviewed => 13,
            Self::Motion => 14,
            Self::Simulated => 15,
        }
    }

    fn max_payload(self) -> usize {
        match self {
            Self::Ready | Self::Failed => 0,
            Self::Mesh | Self::Meshed => mesh_wire::LIMIT,
            Self::Ahead | Self::Motion => solidcraft_engine::browser_ahead::MAX_REQUEST,
            Self::Simulated => 128 << 20,
            Self::Aheaded => solidcraft_engine::browser_ahead::MAX_REPLY,
            Self::Check | Self::Checked => BrowserCheck::MAX_PAYLOAD,
            Self::Transform => BrowserTransform::MAX_REQUEST,
            Self::Transformed => BrowserTransform::MAX_REPLY,
            #[cfg(target_arch = "wasm32")]
            Self::Preview => BrowserPreview::MAX_REQUEST,
            #[cfg(target_arch = "wasm32")]
            Self::Previewed => BrowserPreview::MAX_REPLY,
            #[cfg(target_arch = "wasm32")]
            Self::Gear => BrowserGearPreview::MAX_REQUEST,
            #[cfg(target_arch = "wasm32")]
            Self::GearPreviewed => BrowserGearPreview::MAX_REPLY,
            #[cfg(not(target_arch = "wasm32"))]
            Self::Preview | Self::Previewed | Self::Gear | Self::GearPreviewed => BrowserCheck::MAX_PAYLOAD,
        }
    }
}
pub fn frame(kind: Kind, id: u64, payload: &[u8]) -> Result<Vec<u8>, &'static str> {
    if payload.len() > kind.max_payload() {
        return Err("Form CAD worker payload exceeds its transfer limit");
    }
    let mut bytes = Vec::with_capacity(HEADER + payload.len());
    bytes.extend(MAGIC);
    bytes.push(kind.byte());
    bytes.extend(id.to_le_bytes());
    bytes.extend_from_slice(payload);
    Ok(bytes)
}
pub fn read(bytes: &[u8]) -> Result<(Kind, u64, &[u8]), &'static str> {
    if !bytes.starts_with(MAGIC) {
        return Err("unsupported Form CAD worker protocol");
    }
    let (header, payload) = bytes.split_at_checked(HEADER).ok_or("incomplete Form CAD worker frame")?;
    let id = u64::from_le_bytes(header.get(5..).and_then(|value| value.try_into().ok()).ok_or("missing Form CAD worker job ID")?);
    let kind = match (header.get(4), id, payload.is_empty()) {
        (Some(0), 0, true) => Kind::Ready,
        (Some(1), 1.., false) => Kind::Check,
        (Some(2), 1.., false) => Kind::Checked,
        (Some(3), 0, true) => Kind::Failed,
        (Some(4), 1.., false) => Kind::Preview,
        (Some(5), 1.., false) => Kind::Previewed,
        (Some(6), 1.., false) => Kind::Transform,
        (Some(7), 1.., false) => Kind::Transformed,
        (Some(8), 1.., false) => Kind::Mesh,
        (Some(9), 1.., false) => Kind::Meshed,
        (Some(10), 1.., false) => Kind::Ahead,
        (Some(11), 1.., false) => Kind::Aheaded,
        (Some(12), 1.., false) => Kind::Gear,
        (Some(13), 1.., false) => Kind::GearPreviewed,
        (Some(14), 1.., false) => Kind::Motion,
        (Some(15), 1.., false) => Kind::Simulated,
        _ => return Err("invalid Form CAD worker frame"),
    };
    if payload.len() > kind.max_payload() {
        return Err("Form CAD worker payload exceeds its transfer limit");
    }
    Ok((kind, id, payload))
}

#[cfg(target_arch = "wasm32")]
pub fn frame_bytes(value: wasm_bindgen::JsValue) -> Result<Vec<u8>, &'static str> {
    use wasm_bindgen::JsCast;
    let bytes: js_sys::Uint8Array = value.dyn_into().map_err(|_| "Form CAD worker frame must be bytes")?;
    let maximum = BrowserPreview::MAX_REPLY
        .max(BrowserTransform::MAX_REQUEST)
        .max(BrowserTransform::MAX_REPLY)
        .max(BrowserGearPreview::MAX_REQUEST)
        .max(BrowserGearPreview::MAX_REPLY)
        .max(BrowserCheck::MAX_PAYLOAD)
        .max(mesh_wire::LIMIT)
        .max(solidcraft_engine::browser_ahead::MAX_REPLY);
    if bytes.length() as usize > HEADER + maximum {
        return Err("Form CAD worker frame exceeds its transfer limit");
    }
    Ok(bytes.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direction_job_identity_and_size_are_checked() {
        let request = frame(Kind::Check, u64::MAX, b"exact source").unwrap();
        assert_eq!(read(&request), Ok((Kind::Check, u64::MAX, b"exact source".as_slice())));
        assert!(read(&request[..HEADER - 1]).is_err());
        assert!(read(&frame(Kind::Check, 0, b"exact source").unwrap()).is_err());
        assert!(frame(Kind::Ready, 0, b"unexpected payload").is_err());
        assert!(frame(Kind::Check, 1, &vec![0; BrowserCheck::MAX_PAYLOAD + 1]).is_err());
        let mut oversized = frame(Kind::Check, 1, b"request").unwrap();
        oversized.resize(HEADER + BrowserCheck::MAX_PAYLOAD + 1, 0);
        assert!(read(&oversized).is_err());
        let request = frame(Kind::Preview, 1, b"preview").unwrap();
        assert_eq!(read(&request), Ok((Kind::Preview, 1, b"preview".as_slice())));
    }

    #[test]
    fn transform_request_and_reply_have_bounded_distinct_wire_kinds() {
        for (kind, limit) in [(Kind::Transform, BrowserTransform::MAX_REQUEST), (Kind::Transformed, BrowserTransform::MAX_REPLY)] {
            let bytes = frame(kind, 27, b"qualified transform").unwrap();
            assert_eq!(read(&bytes), Ok((kind, 27, b"qualified transform".as_slice())));
            assert!(read(&frame(kind, 0, b"missing job identity").unwrap()).is_err());
            assert!(read(&frame(kind, 27, &[]).unwrap()).is_err());
            assert!(frame(kind, 27, &vec![0; limit + 1]).is_err());
            let mut oversized = bytes;
            oversized.resize(HEADER + limit + 1, 0);
            assert!(read(&oversized).is_err());
        }
    }

    #[test]
    fn motion_frames_require_a_job_and_a_payload() {
        for kind in [Kind::Motion, Kind::Simulated] {
            let bytes = frame(kind, 1, b"study").unwrap();
            assert_eq!(read(&bytes), Ok((kind, 1, b"study".as_slice())));
            assert!(read(&frame(kind, 0, b"study").unwrap()).is_err());
            assert!(read(&frame(kind, 1, &[]).unwrap()).is_err());
        }
    }

    #[test]
    fn gear_preview_request_and_reply_check_job_identity_and_transfer_bounds() {
        for kind in [Kind::Gear, Kind::GearPreviewed] {
            let bytes = frame(kind, 31, b"gear preview").unwrap();
            assert_eq!(read(&bytes), Ok((kind, 31, b"gear preview".as_slice())));
            assert!(read(&frame(kind, 0, b"missing job identity").unwrap()).is_err());
            assert!(read(&frame(kind, 31, &[]).unwrap()).is_err());
            assert!(frame(kind, 31, &vec![0; kind.max_payload() + 1]).is_err());
            let mut oversized = bytes;
            oversized.resize(HEADER + kind.max_payload() + 1, 0);
            assert!(read(&oversized).is_err());
        }
        assert_ne!(Kind::Gear.byte(), Kind::GearPreviewed.byte());
        assert_ne!(Kind::Gear.byte(), Kind::Preview.byte());
    }

    #[test]
    fn mesh_batches_preserve_reference_buffers_and_reject_stale_or_truncated_data() {
        use super::mesh_wire::*;
        use solidcraft_engine::{
            doc::ModelBody,
            kernel::{self, api::record::Vec3},
        };
        let make = || ModelBody::new("box".into(), kernel::box_solid(Vec3::ZERO, Vec3::new(1., 2., 3.)).unwrap(), 1);
        let mut request = Vec::new();
        assert!(append(&mut request, &make()));
        let response = generate(&request).unwrap();
        let k = key("build", &request);
        let mut cache = seal(&k, &response);
        assert!(checked(&key("other", &request), &cache).is_none());
        assert!(checked(&key("build", b"other"), &cache).is_none());
        let mut batch = decode(checked(&k, &cache).unwrap(), 1).unwrap();
        let body = make();
        assert!(!body.reference_ready());
        assert!(body.accept_reference(batch.pop().unwrap()));
        assert!(body.reference_ready());
        assert_eq!(format!("{:?}", body.mesh_in_place().0), format!("{:?}", make().mesh_in_place().0));
        cache[32] ^= 1;
        assert!(checked(&k, &cache).is_none());
        assert!(decode(&[255; 16], 1).is_none());
        assert!(decode(&response, 2).is_none());
        assert!(decode(&response[..response.len() - 1], 1).is_none());
        assert!(generate(&request[..request.len() - 1]).is_none());
    }
}
