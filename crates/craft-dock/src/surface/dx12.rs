//! Windows: a Direct3D 12 committed resource on a shared heap, opened in the host by NT handle.
//!
//! The guest creates the resource and a share handle and sends the handle's value. The host
//! started the guest, so it holds a process handle with the right to duplicate handles out of
//! it; it duplicates the share handle into itself and opens the resource from that.
//!
//! SolidCraft uses Direct3D 12 on Windows by default. A device on the Vulkan backend is refused.
//!
//! Hence the `unsafe_code` allowance on this module (the crate denies it, see Cargo.toml): creating a shared Direct3D 12 resource, duplicating its NT handle out of the guest, opening it, and wrapping it for wgpu (`create_texture_from_hal`) have no safe API.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::os::windows::io::AsRawHandle;

use wgpu::hal;
use wgpu::hal::api::Dx12;
use windows::Win32::Foundation::{CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, GENERIC_ALL, HANDLE};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_CPU_PAGE_PROPERTY_UNKNOWN, D3D12_HEAP_FLAG_SHARED, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT, D3D12_MEMORY_POOL_UNKNOWN,
    D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS,
    D3D12_RESOURCE_FLAGS, D3D12_RESOURCE_STATE_COMMON, D3D12_TEXTURE_LAYOUT_UNKNOWN, ID3D12Device, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::core::PCWSTR;

use super::{ExportedPool, FORMAT, ImportSource, SharedTexture, SurfaceError, descriptor, err, extent};
use crate::protocol::TextureHandle;
use crate::transport::desktop::Fd;

/// The guest's share handles, kept open until the pool goes away so the host can always
/// duplicate them. Stored as integers so the pool stays `Send`.
pub struct Keep(Vec<usize>);

impl Drop for Keep {
    fn drop(&mut self) {
        for value in self.0.drain(..) {
            // SAFETY: each value is a handle this process created and has not closed.
            let _ = unsafe { CloseHandle(HANDLE(value as *mut c_void)) };
        }
    }
}

fn win_err<T>(what: &str, result: windows::core::Result<T>) -> Result<T, SurfaceError> {
    result.map_err(|e| SurfaceError(format!("{what}: {e}")))
}

fn not_dx12<T>() -> Result<T, SurfaceError> {
    err("the wgpu device is not on the Direct3D 12 backend; on Windows shared textures need it")
}

fn raw_device(device: &wgpu::Device) -> Result<ID3D12Device, SurfaceError> {
    // SAFETY: we only clone the COM pointer (AddRef); nothing is destroyed behind wgpu's back.
    let Some(hal_device) = (unsafe { device.as_hal::<Dx12>() }) else { return not_dx12() };
    Ok(hal_device.raw_device().clone())
}

/// # Safety
/// `resource` must be a 2D BGRA texture of this size created on (or opened by) `device`'s
/// Direct3D 12 device, in the COMMON state.
unsafe fn wrap(device: &wgpu::Device, resource: ID3D12Resource, width: u32, height: u32) -> SharedTexture {
    let hal_texture = unsafe { hal::dx12::Device::texture_from_raw(resource, FORMAT, wgpu::TextureDimension::D2, extent(width, height), 1, 1) };
    // UNINITIALIZED is how wgpu spells the COMMON state a new or freshly opened resource is in.
    let texture = unsafe { device.create_texture_from_hal::<Dx12>(hal_texture, &descriptor(width, height), wgpu::TextureUses::UNINITIALIZED) };
    SharedTexture::new(texture)
}

fn create_shared(d3d: &ID3D12Device, width: u32, height: u32, flags: D3D12_RESOURCE_FLAGS) -> Result<ID3D12Resource, SurfaceError> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_UNKNOWN,
        MemoryPoolPreference: D3D12_MEMORY_POOL_UNKNOWN,
        CreationNodeMask: 0,
        VisibleNodeMask: 0,
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: width as u64,
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: flags,
    };
    let mut resource: Option<ID3D12Resource> = None;
    // SAFETY: all pointers are to live locals; the out parameter receives a new COM reference.
    let created = unsafe { d3d.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_SHARED, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut resource) };
    win_err("CreateCommittedResource (shared)", created)?;
    resource.ok_or_else(|| SurfaceError("CreateCommittedResource returned no resource".into()))
}

pub fn export_pool(device: &wgpu::Device, width: u32, height: u32, count: usize) -> Result<ExportedPool, SurfaceError> {
    let d3d = raw_device(device)?;
    let mut textures = Vec::with_capacity(count);
    let mut handles = Vec::with_capacity(count);
    let mut keep = Keep(Vec::with_capacity(count));
    for _ in 0..count {
        // Simultaneous access is the flag meant for a texture two devices use at once. Not every
        // driver accepts it on a render target, so fall back to a plain shared render target.
        let resource = create_shared(&d3d, width, height, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS)
            .or_else(|first| {
                log::debug!("shared texture without simultaneous access ({first})");
                create_shared(&d3d, width, height, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)
            })?;
        // SAFETY: `resource` is live; no security attributes and no name.
        let handle = win_err("CreateSharedHandle", unsafe { d3d.CreateSharedHandle(&resource, None, GENERIC_ALL.0, PCWSTR::null()) })?;
        keep.0.push(handle.0 as usize);
        handles.push(TextureHandle::Dx12Resource { handle: handle.0 as usize as u64 });
        // SAFETY: created just above on this device, with this size and format.
        textures.push(unsafe { wrap(device, resource, width, height) });
    }
    Ok(ExportedPool { textures, handles, fds: Vec::new(), _keep: keep })
}

pub fn import_pool(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    handles: &[TextureHandle],
    _fds: Vec<Fd>,
    source: &ImportSource<'_>,
) -> Result<Vec<SharedTexture>, SurfaceError> {
    let d3d = raw_device(device)?;
    let guest_process = HANDLE(source.guest.as_raw_handle() as *mut c_void);
    let mut textures = Vec::with_capacity(handles.len());
    for handle in handles {
        let TextureHandle::Dx12Resource { handle } = *handle else {
            return err("the guest sent a texture handle of another platform");
        };
        let theirs = HANDLE(handle as usize as *mut c_void);
        let mut ours = HANDLE::default();
        // SAFETY: `guest_process` is the process handle `std::process` got from CreateProcess,
        // which carries PROCESS_DUP_HANDLE; `theirs` is only meaningful inside that process.
        win_err("DuplicateHandle", unsafe {
            DuplicateHandle(guest_process, theirs, GetCurrentProcess(), &mut ours, 0, false, DUPLICATE_SAME_ACCESS)
        })?;
        let mut resource: Option<ID3D12Resource> = None;
        // SAFETY: `ours` is a valid share handle in this process.
        let opened = unsafe { d3d.OpenSharedHandle(ours, &mut resource) };
        // The resource holds its own reference; our copy of the handle is no longer needed.
        // SAFETY: `ours` was created by DuplicateHandle above.
        let _ = unsafe { CloseHandle(ours) };
        win_err("OpenSharedHandle", opened)?;
        let Some(resource) = resource else { return err("OpenSharedHandle returned no resource") };
        // SAFETY: the guest created it as a BGRA 2D texture of the size it announced.
        textures.push(unsafe { wrap(device, resource, width, height) });
    }
    Ok(textures)
}
