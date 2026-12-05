//! Test bridge orchestration without GPU dispatch. Run's surface methods in
//! this harness mirror the native core; the bridge remains the exact source.
#![allow(dead_code)]
use std::sync::Arc;
struct Device {
    info: wgpu::AdapterInfo,
}
struct Run {
    sample: u32,
    pixels: u32,
    adaptive: Option<Arc<[u8]>>,
    gpu: Arc<Device>,
}
type Err = Box<dyn std::error::Error + Send + Sync>;
impl Run {
    fn reset_tile(&mut self, _: &[u8], _: u32) -> Result<(), Err> {
        unreachable!()
    }
    fn pass(&mut self) -> Result<(), Err> {
        unreachable!()
    }
    fn snapshot_in_tile(&self, _: u32, _: u32, _: u32, _: u32) -> Result<Vec<[f32; 4]>, Err> {
        unreachable!()
    }
}
#[path = "../../../crates/gpu/src/wavefront/qualify_native_region.rs"]
mod qualify_native_region;
