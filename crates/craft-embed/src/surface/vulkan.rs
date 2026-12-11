//! Linux: Vulkan images on memory exported as an opaque file descriptor.
//!
//! Opaque descriptors (rather than dma-bufs) because both ends are the same driver on the same
//! GPU, which is exactly what they are for, and they need no format-modifier negotiation. wgpu
//! enables `VK_KHR_external_memory_fd` by itself whenever the driver has it.
//!
//! The image is created by hand on wgpu's own `VkDevice` and then given to wgpu, which owns the
//! image and its memory from there on.
//!
//! Hence the `unsafe_code` allowance on this module (the crate denies it, see Cargo.toml): exporting Vulkan memory as a file descriptor, importing it, and wrapping the image for wgpu (`create_texture_from_hal`) have no safe API.

#![allow(unsafe_code)]

use std::os::fd::{FromRawFd, IntoRawFd, OwnedFd};

use ash::vk;
use wgpu::hal;
use wgpu::hal::api::Vulkan;

use super::{ExportedPool, FORMAT, HAL_USES, ImportSource, SharedTexture, SurfaceError, descriptor, err, extent};
use crate::protocol::SurfaceHandle;

/// Nothing extra to keep alive on this platform.
pub struct Keep;

const VK_FORMAT: vk::Format = vk::Format::B8G8R8A8_UNORM;
const HANDLE_TYPE: vk::ExternalMemoryHandleTypeFlags = vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD;

fn vk_err<T>(what: &str, result: Result<T, vk::Result>) -> Result<T, SurfaceError> {
    result.map_err(|e| SurfaceError(format!("{what}: {e}")))
}

fn hal_descriptor(width: u32, height: u32) -> hal::TextureDescriptor<'static> {
    hal::TextureDescriptor {
        label: Some("craft-embed shared texture"),
        size: extent(width, height),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: HAL_USES,
        memory_flags: hal::MemoryFlags::empty(),
        view_formats: Vec::new(),
    }
}

/// The image both sides create. Import requires the parameters to match the export exactly, so
/// there is one function for both.
///
/// # Safety
/// `raw` must be a live device.
unsafe fn create_image(raw: &ash::Device, width: u32, height: u32) -> Result<vk::Image, SurfaceError> {
    let mut external = vk::ExternalMemoryImageCreateInfo::default().handle_types(HANDLE_TYPE);
    let info = vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(VK_FORMAT)
        .extent(vk::Extent3D { width, height, depth: 1 })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(
            vk::ImageUsageFlags::COLOR_ATTACHMENT
                | vk::ImageUsageFlags::SAMPLED
                | vk::ImageUsageFlags::TRANSFER_SRC
                | vk::ImageUsageFlags::TRANSFER_DST,
        )
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED)
        .push_next(&mut external);
    vk_err("vkCreateImage", unsafe { raw.create_image(&info, None) })
}

fn has_external_memory(device: &hal::vulkan::Device) -> bool {
    device.enabled_device_extensions().contains(&ash::khr::external_memory_fd::NAME)
}

fn not_vulkan<T>() -> Result<T, SurfaceError> {
    err("the wgpu device is not on the Vulkan backend; on Linux shared textures need Vulkan")
}

pub fn export_pool(device: &wgpu::Device, width: u32, height: u32, count: usize) -> Result<ExportedPool, SurfaceError> {
    let mut textures = Vec::with_capacity(count);
    let mut handles = Vec::with_capacity(count);
    let mut fds = Vec::with_capacity(count);
    for _ in 0..count {
        // The guard from `as_hal` is dropped before wgpu is called again below.
        let (hal_texture, handle, fd) = {
            // SAFETY: the raw handles are used only while the guard is alive, and nothing is
            // destroyed behind wgpu's back.
            let Some(hal_device) = (unsafe { device.as_hal::<Vulkan>() }) else { return not_vulkan() };
            if !has_external_memory(&hal_device) {
                return err("the Vulkan driver lacks VK_KHR_external_memory_fd");
            }
            // SAFETY: see `export_one`.
            unsafe { export_one(&hal_device, width, height)? }
        };
        // SAFETY: the texture was created on this device, matches the descriptor, and is new, so
        // its layout really is undefined.
        let texture = unsafe { device.create_texture_from_hal::<Vulkan>(hal_texture, &descriptor(width, height), wgpu::TextureUses::UNINITIALIZED) };
        textures.push(SharedTexture::new(texture));
        handles.push(handle);
        fds.push(fd);
    }
    Ok(ExportedPool { textures, handles, fds, _keep: Keep })
}

/// # Safety
/// `hal_device` must be the live device the returned texture is then registered with.
unsafe fn export_one(
    hal_device: &hal::vulkan::Device,
    width: u32,
    height: u32,
) -> Result<(hal::vulkan::Texture, SurfaceHandle, OwnedFd), SurfaceError> {
    let raw = hal_device.raw_device();
    let instance = hal_device.shared_instance().raw_instance();

    let image = unsafe { create_image(raw, width, height)? };
    let requirements = unsafe { raw.get_image_memory_requirements(image) };

    let memory_properties = unsafe { instance.get_physical_device_memory_properties(hal_device.raw_physical_device()) };
    let memory_type_index = memory_properties
        .memory_types_as_slice()
        .iter()
        .enumerate()
        .position(|(i, ty)| requirements.memory_type_bits & (1 << i) != 0 && ty.property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL));
    let Some(memory_type_index) = memory_type_index else {
        unsafe { raw.destroy_image(image, None) };
        return err("no device-local memory type fits the shared image");
    };
    let memory_type_index = memory_type_index as u32;

    // A dedicated allocation: several drivers require one for exported images, and the importer
    // must then do the same.
    let mut export = vk::ExportMemoryAllocateInfo::default().handle_types(HANDLE_TYPE);
    let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
    let allocate = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size)
        .memory_type_index(memory_type_index)
        .push_next(&mut export)
        .push_next(&mut dedicated);
    let memory = match unsafe { raw.allocate_memory(&allocate, None) } {
        Ok(memory) => memory,
        Err(e) => {
            unsafe { raw.destroy_image(image, None) };
            return err(format!("vkAllocateMemory (export): {e}"));
        }
    };
    let cleanup = |raw: &ash::Device| unsafe {
        raw.destroy_image(image, None);
        raw.free_memory(memory, None);
    };
    if let Err(e) = unsafe { raw.bind_image_memory(image, memory, 0) } {
        cleanup(raw);
        return err(format!("vkBindImageMemory: {e}"));
    }

    let external = ash::khr::external_memory_fd::Device::new(instance, raw);
    let get = vk::MemoryGetFdInfoKHR::default().memory(memory).handle_type(HANDLE_TYPE);
    let fd = match unsafe { external.get_memory_fd(&get) } {
        // SAFETY: vkGetMemoryFdKHR returns a new descriptor that we now own.
        Ok(fd) => unsafe { OwnedFd::from_raw_fd(fd) },
        Err(e) => {
            cleanup(raw);
            return err(format!("vkGetMemoryFdKHR: {e}"));
        }
    };

    // wgpu-hal takes ownership of both the image and its memory (no drop callback, `Dedicated`).
    let texture = unsafe { hal_device.texture_from_raw(image, &hal_descriptor(width, height), None, hal::vulkan::TextureMemory::Dedicated(memory)) };
    let handle = SurfaceHandle::VulkanOpaqueFd { allocation_size: requirements.size, memory_type_index };
    Ok((texture, handle, fd))
}

pub fn import_pool(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    handles: &[SurfaceHandle],
    fds: Vec<OwnedFd>,
    _source: &ImportSource<'_>,
) -> Result<Vec<SharedTexture>, SurfaceError> {
    if fds.len() != handles.len() {
        return err(format!("{} texture handles arrived with {} descriptors", handles.len(), fds.len()));
    }
    let mut textures = Vec::with_capacity(handles.len());
    for (handle, fd) in handles.iter().zip(fds) {
        let SurfaceHandle::VulkanOpaqueFd { allocation_size, memory_type_index } = *handle else {
            return err("the guest sent a texture handle of another platform");
        };
        let hal_texture = {
            // SAFETY: as in `export_pool`.
            let Some(hal_device) = (unsafe { device.as_hal::<Vulkan>() }) else { return not_vulkan() };
            if !has_external_memory(&hal_device) {
                return err("the Vulkan driver lacks VK_KHR_external_memory_fd");
            }
            // SAFETY: see `import_one`.
            unsafe { import_one(&hal_device, width, height, allocation_size, memory_type_index, fd)? }
        };
        // SAFETY: created on this device and matching the descriptor. From this device's point of
        // view the image is new, so its layout is undefined; see the README on why the guest's
        // pixels survive the first transition in practice.
        let texture = unsafe { device.create_texture_from_hal::<Vulkan>(hal_texture, &descriptor(width, height), wgpu::TextureUses::UNINITIALIZED) };
        textures.push(SharedTexture::new(texture));
    }
    Ok(textures)
}

/// # Safety
/// `hal_device` must be the live device the returned texture is then registered with, and `fd`
/// must be an opaque Vulkan memory descriptor exported by the same driver for an identical image.
unsafe fn import_one(
    hal_device: &hal::vulkan::Device,
    width: u32,
    height: u32,
    allocation_size: u64,
    memory_type_index: u32,
    fd: OwnedFd,
) -> Result<hal::vulkan::Texture, SurfaceError> {
    let raw = hal_device.raw_device();
    let image = unsafe { create_image(raw, width, height)? };

    let fd = fd.into_raw_fd();
    let mut import = vk::ImportMemoryFdInfoKHR::default().handle_type(HANDLE_TYPE).fd(fd);
    let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
    let allocate = vk::MemoryAllocateInfo::default()
        .allocation_size(allocation_size)
        .memory_type_index(memory_type_index)
        .push_next(&mut import)
        .push_next(&mut dedicated);
    // Vulkan owns the descriptor once the allocation succeeds; until then it is still ours.
    let memory = match unsafe { raw.allocate_memory(&allocate, None) } {
        Ok(memory) => memory,
        Err(e) => {
            unsafe {
                libc::close(fd);
                raw.destroy_image(image, None);
            }
            return err(format!("vkAllocateMemory (import): {e}"));
        }
    };
    if let Err(e) = unsafe { raw.bind_image_memory(image, memory, 0) } {
        unsafe {
            raw.destroy_image(image, None);
            raw.free_memory(memory, None);
        }
        return err(format!("vkBindImageMemory: {e}"));
    }
    Ok(unsafe { hal_device.texture_from_raw(image, &hal_descriptor(width, height), None, hal::vulkan::TextureMemory::Dedicated(memory)) })
}
