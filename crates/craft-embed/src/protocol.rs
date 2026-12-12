//! The messages on the control channel. Each is one length-prefixed JSON value (see `channel`).
//!
//! The channel carries lifecycle, frame handoff, input and tool sets. It never carries pixels or
//! design data: pixels cross as shared GPU textures, design data stays in the apps' own files.

use serde::{Deserialize, Serialize};

/// Bumped on any incompatible change. Host and guest must agree exactly in this prototype.
pub const PROTOCOL_VERSION: u32 = 1;

/// Feature `document`, version 1: the host's File › Save reaches the guest (`Save` / `Saved`).
/// A guest lists the features it speaks in `Hello`; the host sends nothing of a feature the guest
/// did not list (docs/embedding-protocol.md, Features).
pub const DOCUMENT: (&str, u32) = ("document", 1);

/// How the guest answered `Save`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SaveOutcome {
    /// Its work is on disk, at `path`.
    Saved { path: String },
    /// Its work had no file yet and the user cancelled choosing one.
    Cancelled,
    /// It could not save, for `reason`.
    Failed { reason: String },
}

/// Identifies the GPU the host renders on. The guest must open the same one: a texture can only
/// be shared between two devices on the same physical adapter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterId {
    /// `wgpu::Backend` as text (`Vulkan`, `Metal`, `Dx12`).
    pub backend: String,
    pub vendor: u32,
    pub device: u32,
    pub name: String,
}

impl AdapterId {
    pub fn of(adapter: &wgpu::Adapter) -> Self {
        let info = adapter.get_info();
        Self { backend: format!("{:?}", info.backend), vendor: info.vendor, device: info.device, name: info.name }
    }
}

/// A named group of tools a guest can show or hide. The guest defines them; the host picks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSet {
    pub id: String,
    pub name: String,
    /// One line an agent (or a person) reads to decide whether to switch the set on.
    pub description: String,
}

/// How one shared texture reaches the other process.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum SurfaceHandle {
    /// Linux: Vulkan memory exported as an opaque file descriptor. The descriptor itself travels
    /// beside the message (SCM_RIGHTS), in the same order as the handles.
    VulkanOpaqueFd { allocation_size: u64, memory_type_index: u32 },
    /// Windows: a Direct3D 12 shared NT handle, as its value in the guest's handle table. The
    /// host duplicates it out of the guest process, which it started and so holds a handle to.
    Dx12SharedHandle { handle: u64 },
    /// macOS: the id of a global IOSurface.
    IoSurface { id: u32 },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum GuestToHost {
    /// First message. The guest says who it is and what it offers.
    Hello {
        protocol: u32,
        app: String,
        tool_sets: Vec<ToolSet>,
        /// The features beyond the core messages the guest speaks, with their versions. Absent
        /// from guests older than the field, which speak none.
        #[serde(default)]
        features: Vec<(String, u32)>,
    },
    /// The pool of shared textures the guest will draw into. Sent after `Welcome` and after every
    /// `Resize`. `generation` goes up by one each time; frames name the generation they belong to.
    SurfaceSet {
        generation: u32,
        width: u32,
        height: u32,
        textures: Vec<SurfaceHandle>,
    },
    /// Texture `index` of `generation` holds a finished frame in its top-left `width` × `height`
    /// pixels (textures are made larger than the panel so a resize rarely needs new ones). The
    /// guest has waited for its GPU work to end and will not touch that texture again until the
    /// host releases it.
    FrameReady {
        generation: u32,
        index: u32,
        width: u32,
        height: u32,
    },
    /// The user changed the tool sets from inside the guest.
    ToolSetsChanged {
        enabled: Vec<String>,
    },
    Goodbye,
    /// The guest has something new to draw (an animation, input, a change) and asks for one
    /// `DrawNext`. It draws on the host's frames, not on a timer of its own.
    RequestFrame,
    /// The answer to `Save { serial }` (feature `document`).
    Saved {
        serial: u32,
        outcome: SaveOutcome,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum HostToGuest {
    /// Reply to `Hello`: everything the guest needs before its first frame.
    Welcome {
        protocol: u32,
        adapter: AdapterId,
        width: u32,
        height: u32,
        pixels_per_point: f32,
        dark_mode: bool,
        /// Tool sets to show. Empty means "the guest's own embedded default".
        tool_sets: Vec<String>,
    },
    Resize {
        width: u32,
        height: u32,
        pixels_per_point: f32,
    },
    /// The host no longer shows this texture; the guest may draw into it again.
    FrameRelease {
        generation: u32,
        index: u32,
    },
    /// Input for the guest's panel, already in panel coordinates (points).
    Input {
        events: Vec<egui::Event>,
        focused: bool,
    },
    ToolSetsSet {
        enabled: Vec<String>,
    },
    Close,
    /// The answer to `RequestFrame`, sent at the start of a host frame that shows the guest, so
    /// the guest draws once per host frame and in step with it. `time_ms` is the host's clock
    /// since it started the guest, for animation.
    DrawNext {
        time_ms: u32,
    },
    /// The user saved in the host: the guest saves its own work too, and answers `Saved` with the
    /// same `serial` (feature `document`). A guest with no file yet asks for one in its panel.
    Save {
        serial: u32,
    },
}
