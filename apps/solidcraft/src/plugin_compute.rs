//! In-process GPU backend for the bounded plugin vector workload.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use eframe::wgpu::{self, util::DeviceExt};
use solidcraft_engine::plugin::{self, HostError, compute};

type Result<T> = std::result::Result<T, HostError>;
const MAX_BYTES: u64 = 16 * 1024 * 1024;
const MAX_ELEMENTS: u32 = 4 * 1024 * 1024;
const WAIT: Duration = Duration::from_secs(3);
static ACTIVE: AtomicBool = AtomicBool::new(false);

struct Permit;
impl Permit {
    fn acquire() -> Result<Self> {
        ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self)
            .map_err(|_| HostError::LimitExceeded { limit: "one active plugin GPU scope".into() })
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::Release);
    }
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    failure: Arc<Mutex<Option<String>>>,
    allocated: u64,
    _permit: Permit,
}

impl Gpu {
    async fn open(permit: Permit) -> Result<Self> {
        let mut options = wgpu::InstanceDescriptor::new_without_display_handle();
        options.backends = wgpu::Backends::PRIMARY;
        let instance = wgpu::Instance::new(options);
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() })
            .await
            .map_err(|error| unavailable(error.to_string()))?;
        if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
            return Err(unavailable("no hardware compute adapter".into()));
        }
        let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor::default()).await.map_err(|error| unavailable(error.to_string()))?;
        let failure = Arc::new(Mutex::new(None));
        let errors = Arc::clone(&failure);
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            if let Ok(mut reason) = errors.lock() {
                *reason = Some(error.to_string());
            }
        }));
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Plugin resident vector update"),
            source: wgpu::ShaderSource::Wgsl(include_str!("plugin_compute.wgsl").into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Plugin resident vector update"),
            layout: None,
            module: &shader,
            entry_point: Some("update"),
            compilation_options: Default::default(),
            cache: None,
        });
        if let Some(error) = scope.pop().await {
            return Err(unavailable(error.to_string()));
        }
        Ok(Self { device, queue, pipeline, failure, allocated: 0, _permit: permit })
    }

    fn check(&self) -> Result<()> {
        let failure = self.failure.lock().map_err(|error| failed(error.to_string()))?;
        match failure.as_ref() {
            Some(reason) => Err(failed(reason.clone())),
            None => Ok(()),
        }
    }

    fn wait(&self) -> Result<()> {
        self.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(WAIT) }).map_err(|error| failed(error.to_string()))?;
        self.check()
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        if self.wait().is_err() {
            self.device.destroy();
        }
    }
}

impl compute::BufferBackend for Gpu {
    type Buffer = wgpu::Buffer;

    fn allocate(&mut self, bytes: u64) -> Result<Self::Buffer> {
        self.check()?;
        // Charge allocations for the entire scope so a released handle never
        // makes its still-in-flight device storage available for reuse in policy.
        self.allocated = self
            .allocated
            .checked_add(bytes)
            .filter(|total| *total <= MAX_BYTES)
            .ok_or_else(|| HostError::LimitExceeded { limit: "plugin GPU allocation bytes per invocation".into() })?;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Plugin compute buffer"),
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.check()?;
        Ok(buffer)
    }

    fn upload(&mut self, buffer: &mut Self::Buffer, offset: u64, bytes: &[u8]) -> Result<()> {
        self.check()?;
        self.queue.write_buffer(buffer, offset, bytes);
        self.check()
    }

    fn download(&mut self, buffer: &Self::Buffer, offset: u64, bytes: u64) -> Result<Vec<u8>> {
        self.check()?;
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Plugin compute readback"),
            size: bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(buffer, offset, &readback, 0, bytes);
        self.queue.submit([encoder.finish()]);
        let (send, receive) = mpsc::channel();
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = send.send(result);
        });
        self.wait()?;
        receive.try_recv().map_err(|error| failed(error.to_string()))?.map_err(|error| failed(error.to_string()))?;
        let data = slice.get_mapped_range().map_err(|error| failed(error.to_string()))?.to_vec();
        readback.unmap();
        Ok(data)
    }

    fn submit_axpy(&mut self, batch: &[compute::ResidentAxpy<'_, Self::Buffer>]) -> Result<()> {
        self.check()?;
        let layout = self.pipeline.get_bind_group_layout(0);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        for operation in batch {
            let mut params = [0; 16];
            params[..4].copy_from_slice(&operation.elements.to_le_bytes());
            params[4..8].copy_from_slice(&operation.alpha.to_le_bytes());
            let uniform = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Plugin compute dispatch parameters"),
                contents: &params,
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let bindings = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: operation.source.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: operation.destination.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: uniform.as_entire_binding() },
                ],
            });
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bindings, &[]);
            pass.dispatch_workgroups(operation.elements.div_ceil(128), 1, 1);
        }
        self.queue.submit([encoder.finish()]);
        self.check()
    }
}

fn unavailable(reason: String) -> HostError {
    HostError::UnsupportedCapability { capability: compute::CAPABILITY.into(), reason }
}

fn failed(reason: String) -> HostError {
    HostError::Trap { reason }
}

pub fn install() -> solidcraft_engine::Result<()> {
    plugin::configure_compute(Box::new(|package| {
        let gpu = pollster::block_on(Gpu::open(Permit::acquire()?))?;
        let limits = compute::Limits {
            live_bytes: MAX_BYTES,
            buffers: 8,
            bytes_per_transfer: 4 * 1024 * 1024,
            total_transfer_bytes: 24 * 1024 * 1024,
            operations_per_batch: 16,
            total_work_items: u64::from(MAX_ELEMENTS) * 16,
        };
        let auth = compute::Authorization { declared: true, approved_package: Some(package) };
        compute::BufferScope::new(gpu, package.into(), limits, auth).map(|scope| Box::new(scope) as Box<dyn compute::Buffers + Send>)
    }))
}
