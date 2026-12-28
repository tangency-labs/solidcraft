// Admission and packing share the strides of the WGSL Triangle and Node.
pub(super) const TRIANGLE_BYTES: u64 = 144;
pub(super) const NODE_BYTES: u64 = 32;

/// Request the adapter's common storage envelope while leaving room for
/// non-storage buffers. Every requested maximum must fit even on adapters
/// below wgpu's default limits. This is not an allocation or a reservation.
pub(super) fn final_device_limits(default_buffer: u64, adapter_buffer: u64, adapter_storage: u64) -> (u64, u64) {
    let buffer_cap = adapter_buffer.min(isize::MAX as u64);
    let storage = buffer_cap.min(adapter_storage);
    (default_buffer.max(storage).min(buffer_cap), storage)
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum BindingError {
    AddressSpace,
    Binding { triangle_bytes: u64, node_bytes: u64, limit: u64 },
}

/// The binary BVH builder reserves up to two CPU nodes per input triangle.
/// Both packed bindings and their indices must be representable before it runs.
pub(super) fn check_bindings(triangles: u64, limit: u64) -> Result<(), BindingError> {
    let nodes = triangles.checked_mul(2).ok_or(BindingError::AddressSpace)?;
    if nodes > u64::from(u32::MAX) {
        return Err(BindingError::AddressSpace);
    }
    let triangle_bytes = triangles.checked_mul(TRIANGLE_BYTES).ok_or(BindingError::AddressSpace)?;
    let node_bytes = nodes.checked_mul(NODE_BYTES).ok_or(BindingError::AddressSpace)?;
    if triangle_bytes > isize::MAX as u64 || node_bytes > isize::MAX as u64 {
        return Err(BindingError::AddressSpace);
    }
    if triangle_bytes > limit || node_bytes > limit {
        return Err(BindingError::Binding { triangle_bytes, node_bytes, limit });
    }
    Ok(())
}

/// Preserve the existing conservative estimate of retained geometry. The
/// total job estimate charges this along with preparation, film and encoding.
pub(super) fn retained_bytes(triangles: u64, vertices: u64, face_appearances: u64) -> Option<u64> {
    triangles.checked_mul(164)?.checked_add(vertices.checked_mul(48)?)?.checked_add(face_appearances.checked_mul(256)?)
}

pub(super) fn total_bytes(terms: [u64; 5]) -> Option<u64> {
    terms.into_iter().try_fold(0_u64, u64::checked_add)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn final_device_limits_use_adapter_limits_for_large_and_small_envelopes() {
        const MIB: u64 = 1 << 20;
        let default_buffer = 256 * MIB;
        let adapter = u64::from(u32::MAX);
        let native = adapter.min(isize::MAX as u64);
        assert_eq!(final_device_limits(default_buffer, adapter, adapter), (native, native));
        assert_eq!(final_device_limits(default_buffer, adapter, 128 * MIB), (default_buffer, 128 * MIB));
        assert_eq!(final_device_limits(default_buffer, 192 * MIB, 128 * MIB), (192 * MIB, 128 * MIB));
        assert_eq!(final_device_limits(default_buffer, 96 * MIB, 128 * MIB), (96 * MIB, 96 * MIB));
        assert_eq!(final_device_limits(default_buffer, adapter, 64 * MIB), (default_buffer, 64 * MIB));
    }

    #[test]
    fn device_binding_not_previous_triangle_count_decides_final_capacity() {
        let count = 2_144_099;
        let need = count * TRIANGLE_BYTES;
        assert!(need > 256 << 20);
        assert_eq!(check_bindings(1_250_002, need), Ok(()));
        assert_eq!(check_bindings(count, need), Ok(()));
        assert_eq!(
            check_bindings(count, need - 1),
            Err(BindingError::Binding { triangle_bytes: need, node_bytes: 2 * count * NODE_BYTES, limit: need - 1 })
        );
        assert!(matches!(check_bindings(1_250_002, 128 << 20), Err(BindingError::Binding { .. })));
    }

    #[test]
    fn rejects_addresses_and_accounting_that_cannot_be_represented() {
        assert_eq!(check_bindings(u64::from(u32::MAX), u64::MAX), Err(BindingError::AddressSpace));
        assert_eq!(check_bindings(u64::MAX, u64::MAX), Err(BindingError::AddressSpace));
        assert_eq!(retained_bytes(2, 6, 3), Some(2 * 164 + 6 * 48 + 3 * 256));
        assert_eq!(retained_bytes(1, u64::MAX / 48, 1), None);
        assert_eq!(retained_bytes(1, 0, u64::MAX), None);
        assert_eq!(total_bytes([u64::MAX - 10, 1, 2, 3, 4]), Some(u64::MAX));
        assert_eq!(total_bytes([u64::MAX - 10, 1, 2, 3, 5]), None);
    }
}
