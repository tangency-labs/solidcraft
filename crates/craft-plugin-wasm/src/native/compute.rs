//! Additive compute imports for current command components.
use super::{HostError, Linker, PluginHost, State};

mod compute_bindings {
    wasmtime::component::bindgen!({ path: "../craft-plugin/wit-compute", world: "compute-buffers" });
}

use compute_bindings::craft::compute::buffers as compute_buffers;

pub(super) fn link_compute<H: PluginHost + 'static>(linker: &mut Linker<State<H>>, granted: &[String]) -> wasmtime::Result<()> {
    if granted.iter().any(|capability| capability == craft_plugin::compute::CAPABILITY) {
        compute_bindings::ComputeBuffers::add_to_linker::<_, wasmtime::component::HasSelf<_>>(linker, |state| state)?;
    }
    Ok(())
}

fn compute_error(error: HostError) -> compute_buffers::ComputeError {
    use compute_buffers::ComputeError;
    match error {
        HostError::PermissionDenied { .. } => ComputeError::Denied,
        HostError::UnsupportedCapability { .. } => ComputeError::Unavailable,
        HostError::InvalidInput { .. } => ComputeError::InvalidInput,
        HostError::LimitExceeded { .. } | HostError::Exhausted { .. } => ComputeError::LimitExceeded,
        HostError::Cancelled => ComputeError::Cancelled,
        _ => ComputeError::BackendFailure,
    }
}

impl<H: PluginHost> State<H> {
    fn compute_access(&mut self) -> std::result::Result<craft_plugin::compute::Access<'_>, compute_buffers::ComputeError> {
        if self.check().is_err() {
            return Err(self.failed.clone().map(compute_error).unwrap_or(compute_buffers::ComputeError::BackendFailure));
        }
        if !self.granted_capabilities.iter().any(|capability| capability == craft_plugin::compute::CAPABILITY) {
            return Err(compute_buffers::ComputeError::Denied);
        }
        self.host.compute_buffers().map_err(compute_error)
    }
}

impl<H: PluginHost> compute_buffers::Host for State<H> {
    fn available(&mut self) -> bool {
        self.compute_access().is_ok_and(|access| access.buffers.authorize(access.authorization).is_ok())
    }

    fn allocate(&mut self, bytes: u64) -> std::result::Result<compute_buffers::BufferHandle, compute_buffers::ComputeError> {
        let access = self.compute_access()?;
        let handle = access.buffers.allocate(bytes, access.authorization).map_err(compute_error)?;
        let (scope, resource) = handle.parts();
        Ok(compute_buffers::BufferHandle { scope, index: resource })
    }

    fn upload(
        &mut self,
        handle: compute_buffers::BufferHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> std::result::Result<(), compute_buffers::ComputeError> {
        let access = self.compute_access()?;
        access
            .buffers
            .upload(craft_plugin::compute::BufferHandle::from_parts(handle.scope, handle.index), offset, &data, access.authorization)
            .map_err(compute_error)
    }

    fn download(
        &mut self,
        handle: compute_buffers::BufferHandle,
        offset: u64,
        bytes: u64,
    ) -> std::result::Result<Vec<u8>, compute_buffers::ComputeError> {
        let access = self.compute_access()?;
        access
            .buffers
            .download(craft_plugin::compute::BufferHandle::from_parts(handle.scope, handle.index), offset, bytes, access.authorization)
            .map_err(compute_error)
    }

    fn submit_axpy(&mut self, batch: Vec<compute_buffers::Axpy>) -> std::result::Result<(), compute_buffers::ComputeError> {
        let access = self.compute_access()?;
        let batch = batch
            .into_iter()
            .map(|operation| craft_plugin::compute::Axpy {
                source: craft_plugin::compute::BufferHandle::from_parts(operation.source.scope, operation.source.index),
                destination: craft_plugin::compute::BufferHandle::from_parts(operation.destination.scope, operation.destination.index),
                elements: operation.elements,
                alpha: operation.alpha,
            })
            .collect::<Vec<_>>();
        access.buffers.submit_axpy(&batch, access.authorization).map_err(compute_error)
    }

    fn release(&mut self, handle: compute_buffers::BufferHandle) -> std::result::Result<(), compute_buffers::ComputeError> {
        let access = self.compute_access()?;
        access.buffers.release(craft_plugin::compute::BufferHandle::from_parts(handle.scope, handle.index)).map_err(compute_error)
    }
}
