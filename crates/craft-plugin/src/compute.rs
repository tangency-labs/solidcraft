//! Experimental compute resource contract. A host creates one scope per invocation.

use std::collections::BTreeMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::{HostError, Result};

pub const CAPABILITY: &str = "gpu-compute@0.1";

static NEXT_SCOPE: Mutex<u64> = Mutex::new(1);

/// Untrusted guest values. Both fields are checked against the active scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BufferHandle {
    scope: u64,
    resource: u64,
}

impl BufferHandle {
    pub fn from_parts(scope: u64, resource: u64) -> Self {
        Self { scope, resource }
    }

    pub fn parts(self) -> (u64, u64) {
        (self.scope, self.resource)
    }
}

/// Host policy, independent of hardware limits.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub live_bytes: u64,
    pub buffers: usize,
    pub bytes_per_transfer: u64,
    pub total_transfer_bytes: u64,
    pub operations_per_batch: usize,
    pub total_work_items: u64,
}

/// One resident vector update, destination += alpha * source, on f32 elements.
#[derive(Clone, Copy, Debug)]
pub struct Axpy {
    pub source: BufferHandle,
    pub destination: BufferHandle,
    pub elements: u32,
    pub alpha: f32,
}

/// A validated operation over backend-owned buffers.
pub struct ResidentAxpy<'a, T> {
    pub source: &'a T,
    pub destination: &'a T,
    pub elements: u32,
    pub alpha: f32,
}

/// Current host authorization. The package identity covers its reviewed bytes.
#[derive(Clone, Copy, Debug)]
pub struct Authorization<'a> {
    pub declared: bool,
    pub approved_package: Option<&'a str>,
}

impl Authorization<'_> {
    fn check(self, package: &str) -> Result<()> {
        if self.declared && !package.is_empty() && self.approved_package == Some(package) {
            Ok(())
        } else {
            Err(HostError::PermissionDenied { permission: "gpu-compute".into() })
        }
    }
}

/// Backend interface for the initial binary buffer operations.
/// The backend supplies zero-initialized allocations.
pub trait BufferBackend {
    type Buffer;

    fn allocate(&mut self, bytes: u64) -> Result<Self::Buffer>;
    fn upload(&mut self, buffer: &mut Self::Buffer, offset: u64, bytes: &[u8]) -> Result<()>;
    fn download(&mut self, buffer: &Self::Buffer, offset: u64, bytes: u64) -> Result<Vec<u8>>;

    /// Submit the batch in order. Later calls see earlier writes. A GPU backend
    /// may queue work and defer synchronization until download. It must keep
    /// in-flight resources alive and accounted for after scope release.
    fn submit_axpy(&mut self, _batch: &[ResidentAxpy<'_, Self::Buffer>]) -> Result<()> {
        Err(HostError::UnsupportedCapability { capability: CAPABILITY.into(), reason: "resident vector submission unavailable".into() })
    }
}

struct Buffer<B> {
    bytes: u64,
    resource: B,
}

/// Validates guest operations before forwarding them to a backend. Dropping
/// this scope releases its handles. The backend owns in-flight resource lifetime.
pub struct BufferScope<B: BufferBackend> {
    package: String,
    limits: Limits,
    scope: u64,
    next_resource: u64,
    live_bytes: u64,
    transferred: u64,
    work_items: u64,
    buffers: BTreeMap<u64, Buffer<B::Buffer>>,
    backend: B,
}

impl<B: BufferBackend> BufferScope<B> {
    pub fn new(backend: B, package: String, limits: Limits, auth: Authorization<'_>) -> Result<Self> {
        auth.check(&package)?;
        let mut next_scope = NEXT_SCOPE.lock().map_err(|_| HostError::Trap { reason: "compute scope allocator is unavailable".into() })?;
        let scope = *next_scope;
        *next_scope = scope.checked_add(1).ok_or_else(|| limit("compute scope identifiers"))?;
        Ok(Self { backend, package, limits, scope, next_resource: 1, live_bytes: 0, transferred: 0, work_items: 0, buffers: BTreeMap::new() })
    }

    pub fn allocate(&mut self, bytes: u64, auth: Authorization<'_>) -> Result<BufferHandle> {
        auth.check(&self.package)?;
        if bytes == 0 || !bytes.is_multiple_of(4) {
            return Err(invalid("size", "buffer size must be a positive multiple of four bytes"));
        }
        let live_bytes =
            self.live_bytes.checked_add(bytes).filter(|total| *total <= self.limits.live_bytes).ok_or_else(|| limit("compute live buffer bytes"))?;
        if self.buffers.len() >= self.limits.buffers {
            return Err(limit("compute buffer count"));
        }
        let resource = self.next_resource;
        let next_resource = resource.checked_add(1).ok_or_else(|| limit("compute buffer identifiers"))?;
        let buffer = self.backend.allocate(bytes)?;
        self.buffers.insert(resource, Buffer { bytes, resource: buffer });
        self.next_resource = next_resource;
        self.live_bytes = live_bytes;
        Ok(BufferHandle { scope: self.scope, resource })
    }

    pub fn upload(&mut self, handle: BufferHandle, offset: u64, bytes: &[u8], auth: Authorization<'_>) -> Result<()> {
        auth.check(&self.package)?;
        let size = u64::try_from(bytes.len()).map_err(|_| limit("compute transfer bytes"))?;
        let total = self.transfer(handle, offset, size)?;
        let buffer = self.buffers.get_mut(&handle.resource).ok_or_else(invalid_buffer)?;
        self.transferred = total;
        self.backend.upload(&mut buffer.resource, offset, bytes)
    }

    pub fn download(&mut self, handle: BufferHandle, offset: u64, bytes: u64, auth: Authorization<'_>) -> Result<Vec<u8>> {
        auth.check(&self.package)?;
        let total = self.transfer(handle, offset, bytes)?;
        let buffer = self.buffers.get(&handle.resource).ok_or_else(invalid_buffer)?;
        self.transferred = total;
        let data = self.backend.download(&buffer.resource, offset, bytes)?;
        if u64::try_from(data.len()).ok() != Some(bytes) {
            return Err(HostError::Trap { reason: "compute backend returned the wrong readback size".into() });
        }
        Ok(data)
    }

    /// Validate the entire batch before handing any operation to the backend.
    /// Each accepted operation reuses the same device allocations by handle.
    pub fn submit_axpy(&mut self, batch: &[Axpy], auth: Authorization<'_>) -> Result<()> {
        auth.check(&self.package)?;
        if batch.is_empty() || batch.len() > self.limits.operations_per_batch {
            return Err(limit("compute operations per batch"));
        }
        let mut validated = Vec::with_capacity(batch.len());
        let mut work_items = self.work_items;
        for operation in batch {
            let source = checked_buffer(&self.buffers, self.scope, operation.source)?;
            let destination = checked_buffer(&self.buffers, self.scope, operation.destination)?;
            let bytes = u64::from(operation.elements) * 4;
            if operation.source == operation.destination
                || bytes == 0
                || bytes > source.bytes
                || bytes > destination.bytes
                || !operation.alpha.is_finite()
            {
                return Err(invalid(
                    "batch",
                    "vector updates need distinct, sufficiently large buffers, a positive element count and a finite scalar",
                ));
            }
            work_items = work_items
                .checked_add(u64::from(operation.elements))
                .filter(|total| *total <= self.limits.total_work_items)
                .ok_or_else(|| limit("compute cumulative work items"))?;
            validated.push(ResidentAxpy {
                source: &source.resource,
                destination: &destination.resource,
                elements: operation.elements,
                alpha: operation.alpha,
            });
        }
        self.work_items = work_items;
        self.backend.submit_axpy(&validated)
    }

    /// Cleanup remains possible after permission revocation.
    pub fn release(&mut self, handle: BufferHandle) -> Result<()> {
        self.buffer(handle)?;
        let buffer = self.buffers.remove(&handle.resource).ok_or_else(invalid_buffer)?;
        self.live_bytes -= buffer.bytes;
        Ok(())
    }

    fn buffer(&self, handle: BufferHandle) -> Result<&Buffer<B::Buffer>> {
        checked_buffer(&self.buffers, self.scope, handle)
    }

    fn transfer(&self, handle: BufferHandle, offset: u64, bytes: u64) -> Result<u64> {
        let buffer = self.buffer(handle)?;
        if !offset.is_multiple_of(4) || bytes == 0 || !bytes.is_multiple_of(4) || !offset.checked_add(bytes).is_some_and(|end| end <= buffer.bytes) {
            return Err(invalid("range", "expected an aligned, nonempty range within the buffer"));
        }
        if bytes > self.limits.bytes_per_transfer {
            return Err(limit("compute transfer size"));
        }
        self.transferred
            .checked_add(bytes)
            .filter(|total| *total <= self.limits.total_transfer_bytes)
            .ok_or_else(|| limit("compute cumulative transfer bytes"))
    }
}

fn checked_buffer<T>(buffers: &BTreeMap<u64, Buffer<T>>, scope: u64, handle: BufferHandle) -> Result<&Buffer<T>> {
    if handle.scope != scope {
        return Err(invalid_buffer());
    }
    buffers.get(&handle.resource).ok_or_else(invalid_buffer)
}

fn invalid_buffer() -> HostError {
    invalid("buffer", "buffer is unknown or outside this compute scope")
}

fn invalid(field: &str, reason: &str) -> HostError {
    HostError::InvalidInput { field: field.into(), reason: reason.into() }
}

fn limit(name: &str) -> HostError {
    HostError::LimitExceeded { limit: name.into() }
}

/// Host-provided type erasure for a backend-specific invocation scope.
pub struct Access<'a> {
    pub buffers: &'a mut dyn Buffers,
    pub authorization: Authorization<'a>,
}

pub trait Buffers {
    fn authorize(&self, auth: Authorization<'_>) -> Result<()>;
    fn allocate(&mut self, bytes: u64, auth: Authorization<'_>) -> Result<BufferHandle>;
    fn upload(&mut self, handle: BufferHandle, offset: u64, bytes: &[u8], auth: Authorization<'_>) -> Result<()>;
    fn download(&mut self, handle: BufferHandle, offset: u64, bytes: u64, auth: Authorization<'_>) -> Result<Vec<u8>>;
    fn submit_axpy(&mut self, batch: &[Axpy], auth: Authorization<'_>) -> Result<()>;
    fn release(&mut self, handle: BufferHandle) -> Result<()>;
}

impl<B: BufferBackend> Buffers for BufferScope<B> {
    fn authorize(&self, auth: Authorization<'_>) -> Result<()> {
        auth.check(&self.package)
    }

    fn allocate(&mut self, bytes: u64, auth: Authorization<'_>) -> Result<BufferHandle> {
        Self::allocate(self, bytes, auth)
    }

    fn upload(&mut self, handle: BufferHandle, offset: u64, bytes: &[u8], auth: Authorization<'_>) -> Result<()> {
        Self::upload(self, handle, offset, bytes, auth)
    }

    fn download(&mut self, handle: BufferHandle, offset: u64, bytes: u64, auth: Authorization<'_>) -> Result<Vec<u8>> {
        Self::download(self, handle, offset, bytes, auth)
    }

    fn submit_axpy(&mut self, batch: &[Axpy], auth: Authorization<'_>) -> Result<()> {
        Self::submit_axpy(self, batch, auth)
    }

    fn release(&mut self, handle: BufferHandle) -> Result<()> {
        Self::release(self, handle)
    }
}
