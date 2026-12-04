use super::{Device, device_error, invalid};
use solidcraft_render::{
    job::{CancelToken, ErrorCode, JobError, Result},
    lighting::environment::EnvironmentSource,
};

pub(super) fn admit(gpu: &Device, source: &EnvironmentSource, textures: bool) -> Result<u64> {
    source.validate()?;
    let info = source.info();
    let bytes = 32 + u64::from(info.width) * u64::from(info.height) * 32;
    if !gpu.supports_hdr_storage(textures) {
        return Err(invalid(
            "Penumbra HDRI needs another native storage binding; this device cannot combine the requested resources",
        ));
    }
    if bytes > gpu.geometry_binding_limit() {
        return Err(JobError::new(
            ErrorCode::LimitExceeded,
            "Penumbra HDRI table exceeds the native binding envelope",
        ));
    }
    Ok(source.admitted_bytes())
}

pub(super) fn pack(source: &EnvironmentSource, cancel: &CancelToken) -> Result<Vec<u8>> {
    let source_info = source.info();
    let prepared = source.prepare(cancel)?;
    let [w, h] = prepared.dimensions();
    let (sin, cos) = source_info.rotation_rad.sin_cos();
    let mut buffer = Vec::new();
    buffer
        .try_reserve_exact(32 + prepared.texels().len() * 32)
        .map_err(|e| JobError::new(ErrorCode::AllocationFailed, e.to_string()))?;
    for v in [w, h, w * h, 0] {
        buffer.extend_from_slice(&v.to_le_bytes());
    }
    for v in [cos as f32, sin as f32, source_info.intensity as f32, 0.0] {
        buffer.extend_from_slice(&v.to_le_bytes());
    }
    for (i, t) in prepared.texels().iter().enumerate() {
        if i % 1024 == 0 {
            cancel.check()?;
        }
        for v in t.rgb.into_iter().chain([t.pdf, t.threshold]) {
            buffer.extend_from_slice(&v.to_le_bytes());
        }
        buffer.extend_from_slice(&t.alias.to_le_bytes());
        buffer.extend_from_slice(&[0; 8]);
    }
    if buffer.is_empty() {
        return Err(device_error("missing HDRI table"));
    }
    Ok(buffer)
}
