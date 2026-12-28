#![cfg(target_os = "windows")]
#![allow(unsafe_code)]

use std::ffi::c_void;
use std::ptr;
use std::time::{Duration, Instant};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{HWND, RPC_E_CHANGED_MODE, S_FALSE, S_OK};
use windows_sys::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::Win32::UI::Shell::{
    TBPF_ERROR, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TBPFLAG, TaskbarList,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateIconFromResourceEx, DestroyIcon, HICON, ICON_BIG, ICON_SMALL, LR_DEFAULTCOLOR,
    SendMessageW, WM_SETICON,
};
use windows_sys::core::{GUID, HRESULT};

const SIZE: usize = 32;
const SAMPLES: usize = 4;
const WORKING_FRAME_INTERVAL: Duration = Duration::from_millis(50);
const FINISHED_BURST_INTERVAL: Duration = Duration::from_millis(50);
const FINISHED_PULSE_INTERVAL: Duration = Duration::from_millis(90);
const ERROR_FRAME_INTERVAL: Duration = Duration::from_millis(120);
const POWER_POLL_INTERVAL: Duration = Duration::from_secs(10);

/// Duration of a single cube's slide-in animation (approximately 0.5 s).
/// Changing this automatically scales both the total slide duration and the hold pause.
const CUBE_SLIDE_DURATION: Duration = Duration::from_millis(500);

const fn working_frames_per_cube(cube_slide_duration: Duration) -> usize {
    let interval_ms = WORKING_FRAME_INTERVAL.as_millis();
    let slide_ms = cube_slide_duration.as_millis();
    let frames = (slide_ms + interval_ms / 2) / interval_ms;
    if frames == 0 { 1 } else { frames as usize }
}

const fn working_slide_duration(cube_slide_duration: Duration) -> Duration {
    let total_frames = working_frames_per_cube(cube_slide_duration) * ANIM_CUBES.len();
    let total_nanos = (total_frames as u128) * WORKING_FRAME_INTERVAL.as_nanos();
    Duration::from_nanos(total_nanos as u64)
}

const fn working_pause_duration(slide_duration: Duration) -> Duration {
    Duration::from_nanos((slide_duration.as_nanos() / 2) as u64)
}

/// Number of animation frames spent sliding each cube from off-screen into place.
const WORKING_FRAMES_PER_CUBE: usize = working_frames_per_cube(CUBE_SLIDE_DURATION);
/// Total number of moving frames where the five cubes slide sequentially into the SolidCraft logo.
const WORKING_MOVE_FRAMES: usize = WORKING_FRAMES_PER_CUBE * ANIM_CUBES.len();
/// Total wall-clock duration of the full slide animation across all five cubes.
const WORKING_SLIDE_DURATION: Duration = working_slide_duration(CUBE_SLIDE_DURATION);
/// Pause holding the complete logo before repeating: exactly half of `WORKING_SLIDE_DURATION`.
const WORKING_PAUSE_DURATION: Duration = working_pause_duration(WORKING_SLIDE_DURATION);
/// First visible moving frame in the Working animation (skipping blank frame 0 so the taskbar
/// icon never vanishes when starting or looping).
const WORKING_START_FRAME: usize = 1;
/// Still frame shown during the pause and when working on battery: the complete assembled logo.
const WORKING_STILL_FRAME: usize = WORKING_MOVE_FRAMES;

/// Number of frames in the pronounced completion burst/shine (20 * 50 ms = 1.0 s).
const FINISHED_BURST_FRAMES: usize = 20;
/// Number of frames in one gentle post-completion breathing pulse cycle (16 * 90 ms = 1.44 s).
const FINISHED_PULSE_FRAMES: usize = 16;
/// Total pre-rendered frames for Finished: initial completion burst followed by looping pulse.
const FINISHED_TOTAL_FRAMES: usize = FINISHED_BURST_FRAMES + FINISHED_PULSE_FRAMES;
/// Still frame shown on battery for Finished: peak of the gentle pulse so completion stays legible.
const FINISHED_STILL_FRAME: usize = FINISHED_BURST_FRAMES + FINISHED_PULSE_FRAMES / 2;
/// Exact `0.5 - 0.5 * cos(2*pi*k/16)` pulse weights for the gentle post-completion breathing loop.
const FINISHED_PULSE: [f32; FINISHED_PULSE_FRAMES] = [
    0.0,
    0.038_060_2,
    0.146_446_6,
    0.308_658_3,
    0.5,
    0.691_341_7,
    0.853_553_4,
    0.961_939_8,
    1.0,
    0.961_939_8,
    0.853_553_4,
    0.691_341_7,
    0.5,
    0.308_658_3,
    0.146_446_6,
    0.038_060_2,
];

/// Number of frames in one smooth red-orange glow pulse cycle.
const ERROR_FRAME_COUNT: usize = 12;
/// Still frame shown on battery for Error: peak red-orange glow so the state stays legible.
const ERROR_STILL_FRAME: usize = ERROR_FRAME_COUNT / 2;
/// Exact `0.5 - 0.5 * cos(2*pi*k/12)` pulse weights for each error frame.
const ERROR_PULSE: [f32; ERROR_FRAME_COUNT] = [
    0.0,
    0.066_987_3,
    0.25,
    0.5,
    0.75,
    0.933_012_7,
    1.0,
    0.933_012_7,
    0.75,
    0.5,
    0.25,
    0.066_987_3,
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentAvatarState {
    #[default]
    Disconnected,
    Listening,
    /// Agent turn is paused waiting for user approval or input.
    Waiting,
    Planning,
    Building,
    Idle,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VisualMode {
    Disconnected,
    Idle,
    Working,
    Finished,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TaskbarProgressState {
    None,
    Indeterminate,
    Complete,
    Error,
}

impl AgentAvatarState {
    fn visual_mode(self) -> VisualMode {
        match self {
            Self::Disconnected => VisualMode::Disconnected,
            Self::Idle | Self::Listening | Self::Waiting => VisualMode::Idle,
            Self::Planning | Self::Building => VisualMode::Working,
            Self::Error => VisualMode::Error,
        }
    }
}

impl VisualMode {
    fn for_transition(
        prev_state: AgentAvatarState,
        prev_mode: Self,
        next_state: AgentAvatarState,
    ) -> Self {
        match next_state {
            AgentAvatarState::Listening
                if matches!(prev_state, AgentAvatarState::Planning | AgentAvatarState::Building)
                    || prev_mode == Self::Finished =>
            {
                Self::Finished
            }
            // Keep pulsing in Finished across the automatic Listening -> Idle quiet timeout
            // until the user interacts with the window (or new work / error / disconnect).
            AgentAvatarState::Idle if prev_mode == Self::Finished => Self::Finished,
            _ => next_state.visual_mode(),
        }
    }

    fn is_animated(self) -> bool {
        matches!(self, Self::Working | Self::Finished | Self::Error)
    }

    fn still_frame(self) -> usize {
        match self {
            Self::Disconnected | Self::Idle => 0,
            Self::Working => WORKING_STILL_FRAME,
            Self::Finished => FINISHED_STILL_FRAME,
            Self::Error => ERROR_STILL_FRAME,
        }
    }

    fn ac_resume_frame(self) -> usize {
        match self {
            // Start Working on the first visible sliding frame so the taskbar icon never disappears.
            Self::Working => WORKING_START_FRAME,
            // When returning to AC power while already in Finished, resume the gentle pulse loop
            // rather than replaying the initial completion burst.
            Self::Finished => FINISHED_BURST_FRAMES,
            Self::Disconnected | Self::Idle | Self::Error => 0,
        }
    }

    fn start_frame(self) -> usize {
        match self {
            Self::Working => WORKING_START_FRAME,
            Self::Disconnected | Self::Idle | Self::Finished | Self::Error => 0,
        }
    }

    fn step_duration(self, frame: usize) -> Duration {
        match self {
            Self::Working if frame >= WORKING_STILL_FRAME => WORKING_PAUSE_DURATION,
            Self::Working => WORKING_FRAME_INTERVAL,
            Self::Finished if frame < FINISHED_BURST_FRAMES => FINISHED_BURST_INTERVAL,
            Self::Finished => FINISHED_PULSE_INTERVAL,
            Self::Error => ERROR_FRAME_INTERVAL,
            Self::Disconnected | Self::Idle => POWER_POLL_INTERVAL,
        }
    }

    fn next_frame(self, frame: usize) -> usize {
        match self {
            Self::Working => {
                if frame >= WORKING_STILL_FRAME {
                    WORKING_START_FRAME
                } else {
                    frame + 1
                }
            }
            Self::Finished => {
                let next = frame + 1;
                if next < FINISHED_TOTAL_FRAMES {
                    next
                } else {
                    FINISHED_BURST_FRAMES
                }
            }
            Self::Error => (frame + 1) % ERROR_FRAME_COUNT,
            Self::Disconnected | Self::Idle => 0,
        }
    }

    fn taskbar_progress(self) -> TaskbarProgressState {
        match self {
            Self::Disconnected | Self::Idle => TaskbarProgressState::None,
            Self::Working => TaskbarProgressState::Indeterminate,
            Self::Finished => TaskbarProgressState::Complete,
            Self::Error => TaskbarProgressState::Error,
        }
    }
}

/// Interface ID of `ITaskbarList3` (`{EA1AFB91-9E28-4B86-90E9-9E9F8A5EEFAF}`).
const IID_ITASKBARLIST3: GUID = GUID::from_u128(0xea1afb91_9e28_4b86_90e9_9e9f8a5eefaf);

#[repr(C)]
struct ITaskbarList3Vtbl {
    _query_interface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    _add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    hr_init: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    _add_tab: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT,
    _delete_tab: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT,
    _activate_tab: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT,
    _set_active_alt: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT,
    _mark_fullscreen_window: unsafe extern "system" fn(*mut c_void, HWND, i32) -> HRESULT,
    set_progress_value: unsafe extern "system" fn(*mut c_void, HWND, u64, u64) -> HRESULT,
    set_progress_state: unsafe extern "system" fn(*mut c_void, HWND, TBPFLAG) -> HRESULT,
}

#[repr(C)]
struct ITaskbarList3 {
    lp_vtbl: *const ITaskbarList3Vtbl,
}

struct TaskbarProgress {
    list: *mut ITaskbarList3,
    com_initialized: bool,
}

impl TaskbarProgress {
    fn try_init() -> Option<Self> {
        // SAFETY: Standard Win32 COM initialization for the calling UI thread.
        let init_hr = unsafe {
            CoInitializeEx(
                ptr::null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        };
        let com_initialized = match init_hr {
            S_OK | S_FALSE => true,
            RPC_E_CHANGED_MODE => false,
            _ => return None,
        };

        let mut raw: *mut c_void = ptr::null_mut();
        // SAFETY: `TaskbarList` and `IID_ITASKBARLIST3` are valid GUIDs and `raw` is a valid out-pointer.
        let create_hr = unsafe {
            CoCreateInstance(
                &TaskbarList,
                ptr::null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_ITASKBARLIST3,
                &mut raw,
            )
        };
        if create_hr < 0 || raw.is_null() {
            if com_initialized {
                // SAFETY: Balances the successful `CoInitializeEx` call above.
                unsafe {
                    CoUninitialize();
                }
            }
            return None;
        }

        let list = raw.cast::<ITaskbarList3>();
        // SAFETY: `list` is a live COM object implementing `ITaskbarList3` with a valid vtable.
        let hr_init = unsafe { ((*(*list).lp_vtbl).hr_init)(list.cast()) };
        if hr_init < 0 {
            // SAFETY: Releases the COM object acquired from `CoCreateInstance`.
            unsafe {
                ((*(*list).lp_vtbl).release)(list.cast());
            }
            if com_initialized {
                // SAFETY: Balances the successful `CoInitializeEx` call above.
                unsafe {
                    CoUninitialize();
                }
            }
            return None;
        }

        Some(Self { list, com_initialized })
    }

    fn apply(&self, hwnd: HWND, state: TaskbarProgressState) {
        if self.list.is_null() || hwnd.is_null() {
            return;
        }
        // SAFETY: `self.list` is an initialized `ITaskbarList3` alive for `&self`, and `hwnd` is
        // the live main window handle. For `Complete` and `Error`, `SetProgressValue` runs before
        // `SetProgressState` so Windows preserves the requested state at 100/100.
        unsafe {
            let vtbl = &*(*self.list).lp_vtbl;
            match state {
                TaskbarProgressState::None => {
                    let _ = (vtbl.set_progress_state)(self.list.cast(), hwnd, TBPF_NOPROGRESS);
                }
                TaskbarProgressState::Indeterminate => {
                    let _ = (vtbl.set_progress_state)(self.list.cast(), hwnd, TBPF_INDETERMINATE);
                }
                TaskbarProgressState::Complete => {
                    let _ = (vtbl.set_progress_value)(self.list.cast(), hwnd, 100, 100);
                    let _ = (vtbl.set_progress_state)(self.list.cast(), hwnd, TBPF_NORMAL);
                }
                TaskbarProgressState::Error => {
                    let _ = (vtbl.set_progress_value)(self.list.cast(), hwnd, 100, 100);
                    let _ = (vtbl.set_progress_state)(self.list.cast(), hwnd, TBPF_ERROR);
                }
            }
        }
    }
}

impl Drop for TaskbarProgress {
    fn drop(&mut self) {
        if !self.list.is_null() {
            // SAFETY: Releases our COM reference before calling `CoUninitialize`.
            unsafe {
                ((*(*self.list).lp_vtbl).release)(self.list.cast());
            }
            self.list = ptr::null_mut();
        }
        if self.com_initialized {
            self.com_initialized = false;
            // SAFETY: Balances the `CoInitializeEx` call made in `try_init`.
            unsafe {
                CoUninitialize();
            }
        }
    }
}

pub struct TaskbarAvatar {
    state: AgentAvatarState,
    mode: VisualMode,
    frame: usize,
    last_frame: Instant,
    last_power_check: Instant,
    on_ac_power: bool,
    applied_icon: Option<HICON>,
    applied_progress: Option<(HWND, TaskbarProgressState)>,
    taskbar_init_retry_at: Option<Instant>,
    taskbar: Option<TaskbarProgress>,
    icon_still: Option<HICON>,
    frames_working: Vec<HICON>,
    frames_finished: Vec<HICON>,
    frames_error: Vec<HICON>,
}

impl Default for TaskbarAvatar {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskbarAvatar {
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            state: AgentAvatarState::Disconnected,
            mode: VisualMode::Disconnected,
            frame: 0,
            last_frame: now,
            last_power_check: now,
            on_ac_power: true,
            applied_icon: None,
            applied_progress: None,
            taskbar_init_retry_at: None,
            taskbar: None,
            icon_still: None,
            frames_working: Vec::new(),
            frames_finished: Vec::new(),
            frames_error: Vec::new(),
        }
    }

    fn ensure_still_icon(&mut self) -> HICON {
        if let Some(icon) = self.icon_still {
            return icon;
        }
        let icon = rgba_to_hicon(&render_full_logo());
        self.icon_still = Some(icon);
        icon
    }

    fn ensure_icons_for_mode(&mut self, mode: VisualMode) {
        match mode {
            VisualMode::Disconnected => {}
            VisualMode::Idle => {
                let _ = self.ensure_still_icon();
            }
            VisualMode::Working => {
                let _ = self.ensure_still_icon();
                if self.frames_working.is_empty() {
                    self.frames_working = (0..WORKING_MOVE_FRAMES)
                        .map(|f| rgba_to_hicon(&render_working_frame(f)))
                        .collect();
                }
            }
            VisualMode::Finished => {
                let _ = self.ensure_still_icon();
                if self.frames_finished.is_empty() {
                    self.frames_finished = (0..FINISHED_BURST_FRAMES)
                        .map(|f| rgba_to_hicon(&render_finished_burst_frame(f)))
                        .chain(
                            (0..FINISHED_PULSE_FRAMES)
                                .map(|f| rgba_to_hicon(&render_finished_pulse_frame(f))),
                        )
                        .collect();
                }
            }
            VisualMode::Error => {
                if self.frames_error.is_empty() {
                    self.frames_error = (0..ERROR_FRAME_COUNT)
                        .map(|f| rgba_to_hicon(&render_error_frame(f)))
                        .collect();
                }
            }
        }
    }

    pub fn set_state(&mut self, window: &dyn HasWindowHandle, next: AgentAvatarState) {
        if self.state == next {
            return;
        }
        let prev_state = self.state;
        let prev_mode = self.mode;
        let next_mode = VisualMode::for_transition(prev_state, prev_mode, next);
        self.state = next;
        self.mode = next_mode;

        if prev_mode == next_mode {
            return;
        }

        let now = Instant::now();
        if next_mode.is_animated() {
            self.on_ac_power = query_ac_power();
            self.last_power_check = now;
            self.frame = if self.on_ac_power {
                next_mode.start_frame()
            } else {
                next_mode.still_frame()
            };
            self.last_frame = now;
        } else {
            self.frame = 0;
        }
        self.apply_current_icon(window);
    }

    pub fn is_finished(&self) -> bool {
        self.mode == VisualMode::Finished
    }

    pub fn is_error(&self) -> bool {
        self.mode == VisualMode::Error
    }

    /// Dismisses the pulsing completion or error indicator once the user interacts with
    /// SolidCraft, returning the taskbar icon and progress bar to the calm Idle state.
    pub fn acknowledge_interaction(&mut self, window: &dyn HasWindowHandle) {
        if !matches!(self.mode, VisualMode::Finished | VisualMode::Error) {
            return;
        }
        self.mode = VisualMode::Idle;
        self.frame = 0;
        self.apply_current_icon(window);
    }

    pub fn tick(&mut self, window: &dyn HasWindowHandle) -> Option<Duration> {
        let mode = self.mode;
        if !mode.is_animated() {
            return None;
        }

        let now = Instant::now();
        if now.saturating_duration_since(self.last_power_check) >= POWER_POLL_INTERVAL {
            self.last_power_check = now;
            let ac = query_ac_power();
            if ac != self.on_ac_power {
                self.on_ac_power = ac;
                if !ac {
                    self.frame = mode.still_frame();
                    self.apply_current_icon(window);
                } else {
                    self.frame = mode.ac_resume_frame();
                    self.last_frame = now;
                    self.apply_current_icon(window);
                }
            }
        }

        if !self.on_ac_power {
            return Some(
                POWER_POLL_INTERVAL
                    .saturating_sub(now.saturating_duration_since(self.last_power_check)),
            );
        }

        let step = mode.step_duration(self.frame);
        if now.saturating_duration_since(self.last_frame) >= step {
            self.last_frame = now;
            let next = mode.next_frame(self.frame);
            if next != self.frame {
                self.frame = next;
                self.apply_current_icon(window);
            }
        }

        let frame_wait = mode
            .step_duration(self.frame)
            .saturating_sub(now.saturating_duration_since(self.last_frame));
        let power_wait =
            POWER_POLL_INTERVAL.saturating_sub(now.saturating_duration_since(self.last_power_check));
        Some(frame_wait.min(power_wait))
    }

    fn current_icon(&self) -> Option<HICON> {
        match self.mode {
            VisualMode::Disconnected => None,
            VisualMode::Idle => self.icon_still,
            VisualMode::Working => {
                if self.frame < self.frames_working.len() {
                    self.frames_working.get(self.frame).copied()
                } else {
                    self.icon_still
                }
            }
            VisualMode::Finished => {
                if self.frame < self.frames_finished.len() {
                    self.frames_finished.get(self.frame).copied()
                } else {
                    self.icon_still
                }
            }
            VisualMode::Error => {
                let len = self.frames_error.len().max(1);
                self.frames_error.get(self.frame % len).copied()
            }
        }
    }

    fn apply_taskbar_progress(&mut self, hwnd: HWND) {
        let desired = self.mode.taskbar_progress();
        if self.applied_progress == Some((hwnd, desired)) {
            return;
        }
        if self.taskbar.is_none() {
            let now = Instant::now();
            if self.taskbar_init_retry_at.is_some_and(|at| now < at) {
                return;
            }
            self.taskbar = TaskbarProgress::try_init();
            self.taskbar_init_retry_at = if self.taskbar.is_some() {
                None
            } else {
                Some(now + POWER_POLL_INTERVAL)
            };
        }
        if let Some(taskbar) = &self.taskbar {
            taskbar.apply(hwnd, desired);
            self.applied_progress = Some((hwnd, desired));
        }
    }

    fn apply_current_icon(&mut self, window: &dyn HasWindowHandle) {
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(w) = handle.as_raw() else {
            return;
        };
        let hwnd = w.hwnd.get() as HWND;

        self.apply_taskbar_progress(hwnd);
        self.ensure_icons_for_mode(self.mode);

        if self.mode == VisualMode::Disconnected {
            self.applied_icon = None;
            crate::native_frame::set_class_icon(window);
            // SAFETY: `hwnd` is the live main window; passing 0 clears the per-window icon so
            // Windows falls back to the class icon restored above.
            unsafe {
                SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, 0);
                SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, 0);
            }
            return;
        }

        let Some(icon) = self.current_icon() else {
            return;
        };
        if icon.is_null() || self.applied_icon == Some(icon) {
            return;
        }
        self.applied_icon = Some(icon);
        // SAFETY: `hwnd` is the live main window and `icon` is an owned HICON alive for `self`.
        unsafe {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, icon as isize);
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, icon as isize);
        }
    }
}

impl Drop for TaskbarAvatar {
    fn drop(&mut self) {
        // Drop COM `ITaskbarList3` explicitly before destroying icons.
        self.taskbar = None;

        if let Some(icon) = self.icon_still
            && !icon.is_null()
        {
            // SAFETY: `self.icon_still` was created by `CreateIconFromResourceEx` and is destroyed once.
            unsafe {
                DestroyIcon(icon);
            }
        }
        for list in [&self.frames_working, &self.frames_finished, &self.frames_error] {
            for &icon in list {
                if !icon.is_null() {
                    // SAFETY: each `icon` was created by `CreateIconFromResourceEx` and is destroyed once.
                    unsafe {
                        DestroyIcon(icon);
                    }
                }
            }
        }
    }
}

fn query_ac_power() -> bool {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: `status` is a valid out-pointer to `SYSTEM_POWER_STATUS`.
    let ok = unsafe { GetSystemPowerStatus(&mut status) };
    if ok == 0 {
        return true;
    }
    status.ACLineStatus != 0
}

// ---------------------------------------------------------------------------
// SolidCraft cube logo geometry & brand gradients (assets/branding/logo/solidcraft-mark.svg)
// ---------------------------------------------------------------------------

const SVG_CX: f32 = 512.0;
const SVG_CY: f32 = 505.582;
const SVG_HEIGHT: f32 = 904.436;
/// Logo height in pixels inside the 32x32 icon, leaving room for the glow and sliding cubes.
const LOGO_PX_HEIGHT: f32 = 27.5;
const SVG_TO_PX: f32 = LOGO_PX_HEIGHT / SVG_HEIGHT;
const PX_TO_SVG: f32 = SVG_HEIGHT / LOGO_PX_HEIGHT;
const HALF_SIZE: f32 = (SIZE as f32) * 0.5;

/// Isometric unit-cube basis vectors in SVG coordinates (centered at `(1, 1, 1)` -> `(SVG_CX, SVG_CY)`).
const ISO_UX: f32 = 197.80;
const ISO_VY: f32 = 113.055;
/// Half-gap in unit-cube space matching the transparent face seams in `solidcraft-mark.svg`.
const FACE_GAP: f32 = 0.068;

#[derive(Clone, Copy)]
struct LinearGradient {
    p0: [f32; 2],
    p1: [f32; 2],
    c0: [f32; 3],
    c1: [f32; 3],
}

impl LinearGradient {
    fn sample(self, x: f32, y: f32) -> [f32; 3] {
        let dx = self.p1[0] - self.p0[0];
        let dy = self.p1[1] - self.p0[1];
        let denom = dx * dx + dy * dy;
        let t = if denom > 0.0 {
            (((x - self.p0[0]) * dx + (y - self.p0[1]) * dy) / denom).clamp(0.0, 1.0)
        } else {
            0.0
        };
        lerp_rgb(self.c0, self.c1, t)
    }
}

struct LogoFace {
    poly: &'static [[f32; 2]],
    blue: LinearGradient,
    error: LinearGradient,
    hot: [f32; 3],
}

const FACE_SC1_POLY: &[[f32; 2]] = &[
    [547.883, 282.66],
    [709.797, 188.211],
    [709.797, 375.985],
];

const FACE_SC2_POLY: &[[f32; 2]] = &[
    [727.797, 593.626],
    [727.797, 407.136],
    [889.571, 500.381],
];

const FACE_SC3_POLY: &[[f32; 2]] = &[
    [530.0, 521.17],
    [691.797, 427.912],
    [691.797, 655.928],
    [907.594, 531.545],
    [907.594, 740.159],
    [530.0, 957.8],
];

const FACE_SC4_POLY: &[[f32; 2]] = &[
    [116.406, 510.769],
    [116.406, 303.529],
    [494.0, 521.17],
    [494.0, 957.8],
    [314.203, 854.167],
    [314.203, 624.777],
];

const FACE_SC5_POLY: &[[f32; 2]] = &[
    [134.374, 272.334],
    [512.0, 53.364],
    [691.828, 157.015],
    [476.117, 282.846],
    [673.752, 396.761],
    [512.0, 489.993],
];

const LOGO_FACES: [LogoFace; 5] = [
    // sc1: upper step inner side
    LogoFace {
        poly: FACE_SC1_POLY,
        blue: LinearGradient {
            p0: [619.14, 179.734],
            p1: [694.687, 396.761],
            c0: [29.0, 99.0, 198.0],
            c1: [21.0, 73.0, 158.0],
        },
        error: LinearGradient {
            p0: [619.14, 179.734],
            p1: [694.687, 396.761],
            c0: [196.0, 38.0, 20.0],
            c1: [140.0, 20.0, 12.0],
        },
        hot: [255.0, 112.0, 46.0],
    },
    // sc2: lower step top
    LogoFace {
        poly: FACE_SC2_POLY,
        blue: LinearGradient {
            p0: [619.14, 413.244],
            p1: [790.839, 605.547],
            c0: [69.0, 159.0, 255.0],
            c1: [35.0, 121.0, 231.0],
        },
        error: LinearGradient {
            p0: [619.14, 413.244],
            p1: [790.839, 605.547],
            c0: [255.0, 126.0, 44.0],
            c1: [232.0, 68.0, 22.0],
        },
        hot: [255.0, 204.0, 98.0],
    },
    // sc3: right face
    LogoFace {
        poly: FACE_SC3_POLY,
        blue: LinearGradient {
            p0: [632.876, 399.508],
            p1: [783.971, 968.175],
            c0: [27.0, 102.0, 207.0],
            c1: [18.0, 69.0, 150.0],
        },
        error: LinearGradient {
            p0: [632.876, 399.508],
            p1: [783.971, 968.175],
            c0: [188.0, 34.0, 18.0],
            c1: [126.0, 16.0, 12.0],
        },
        hot: [248.0, 96.0, 38.0],
    },
    // sc4: left face
    LogoFace {
        poly: FACE_SC4_POLY,
        blue: LinearGradient {
            p0: [207.063, 303.357],
            p1: [426.837, 968.175],
            c0: [37.0, 141.0, 245.0],
            c1: [20.0, 97.0, 218.0],
        },
        error: LinearGradient {
            p0: [207.063, 303.357],
            p1: [426.837, 968.175],
            c0: [242.0, 72.0, 26.0],
            c1: [198.0, 34.0, 16.0],
        },
        hot: [255.0, 148.0, 60.0],
    },
    // sc5: top face
    LogoFace {
        poly: FACE_SC5_POLY,
        blue: LinearGradient {
            p0: [385.63, 53.364],
            p1: [522.989, 510.769],
            c0: [81.0, 173.0, 255.0],
            c1: [43.0, 131.0, 241.0],
        },
        error: LinearGradient {
            p0: [385.63, 53.364],
            p1: [522.989, 510.769],
            c0: [255.0, 146.0, 58.0],
            c1: [240.0, 82.0, 28.0],
        },
        hot: [255.0, 218.0, 118.0],
    },
];

/// Neighbor indices for each edge of a cube's three visible faces so coplanar faces merge
/// smoothly as neighboring cubes click into place.
#[derive(Clone, Copy)]
struct CubeSpec {
    target: [f32; 3],
    /// Off-screen spawn offset in unit-cube space along an isometric axis.
    offset: [f32; 3],
    top_face: usize,
    left_face: usize,
    right_face: usize,
    /// Coplanar top-face neighbors: `[x_neg, x_pos, y_neg, y_pos]`.
    top_nb: [Option<usize>; 4],
    /// Coplanar left-face neighbors: `[x_neg, x_pos, z_neg, z_pos]`.
    left_nb: [Option<usize>; 4],
    /// Coplanar right-face neighbors: `[y_neg, y_pos, z_neg, z_pos]`.
    right_nb: [Option<usize>; 4],
}

/// The five unit cubes of the SolidCraft mark in a 2x2x2 isometric grid.
/// Each offset spawns the cube completely outside the 32x32 icon canvas so it slides in fully
/// from off-screen without popping in on the palette.
const ANIM_CUBES: [CubeSpec; 5] = [
    // 0: bottom-right (1, 0, 0) — slides in from off the right edge along +X.
    CubeSpec {
        target: [1.0, 0.0, 0.0],
        offset: [2.8, 0.0, 0.0],
        top_face: 1,
        left_face: 3,
        right_face: 2,
        top_nb: [None, None, None, None],
        left_nb: [None, None, None, None],
        right_nb: [None, Some(1), None, None],
    },
    // 1: bottom-front (1, 1, 0) — slides in from off the bottom-left edge along +Y.
    CubeSpec {
        target: [1.0, 1.0, 0.0],
        offset: [0.0, 3.8, 0.0],
        top_face: 4,
        left_face: 3,
        right_face: 2,
        top_nb: [None, None, None, None],
        left_nb: [None, None, None, Some(4)],
        right_nb: [Some(0), None, None, Some(4)],
    },
    // 2: top-back (0, 0, 1) — drops in from off the top edge along +Z.
    CubeSpec {
        target: [0.0, 0.0, 1.0],
        offset: [0.0, 0.0, 2.5],
        top_face: 4,
        left_face: 3,
        right_face: 0,
        top_nb: [None, None, None, Some(3)],
        left_nb: [None, None, None, None],
        right_nb: [None, None, None, None],
    },
    // 3: top-left (0, 1, 1) — slides in from off the upper-left edge along -X.
    CubeSpec {
        target: [0.0, 1.0, 1.0],
        offset: [-2.8, 0.0, 0.0],
        top_face: 4,
        left_face: 3,
        right_face: 2,
        top_nb: [None, Some(4), Some(2), None],
        left_nb: [None, Some(4), None, None],
        right_nb: [None, None, None, None],
    },
    // 4: top-front capstone (1, 1, 1) — drops in from off the top edge along +Z.
    CubeSpec {
        target: [1.0, 1.0, 1.0],
        offset: [0.0, 0.0, 3.5],
        top_face: 4,
        left_face: 3,
        right_face: 2,
        top_nb: [Some(3), None, None, None],
        left_nb: [Some(3), None, Some(1), None],
        right_nb: [None, None, Some(1), None],
    },
];

#[derive(Clone, Copy)]
struct ActiveCube {
    pos: [f32; 3],
    delta_svg: [f32; 2],
    progress: f32,
    visible: bool,
}

fn px_to_svg(px: f32, py: f32) -> (f32, f32) {
    (
        SVG_CX + (px - HALF_SIZE) * PX_TO_SVG,
        SVG_CY + (py - HALF_SIZE) * PX_TO_SVG,
    )
}

fn lerp_rgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn pack_bgra(r: f32, g: f32, b: f32, a: f32) -> u32 {
    let a_u8 = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
    if a_u8 == 0 {
        return 0;
    }
    let r_u8 = r.clamp(0.0, 255.0).round() as u8;
    let g_u8 = g.clamp(0.0, 255.0).round() as u8;
    let b_u8 = b.clamp(0.0, 255.0).round() as u8;
    u32::from_le_bytes([b_u8, g_u8, r_u8, a_u8])
}

fn point_in_polygon(x: f32, y: f32, poly: &[[f32; 2]]) -> bool {
    let mut inside = false;
    let len = poly.len();
    if len < 3 {
        return false;
    }
    let mut prev = poly[len - 1];
    for &curr in poly {
        let crosses = (curr[1] > y) != (prev[1] > y);
        if crosses {
            let x_int = (prev[0] - curr[0]) * (y - curr[1]) / (prev[1] - curr[1]) + curr[0];
            if x < x_int {
                inside = !inside;
            }
        }
        prev = curr;
    }
    inside
}

fn dist_sq_to_segment(px: f32, py: f32, a: [f32; 2], b: [f32; 2]) -> f32 {
    let vx = b[0] - a[0];
    let vy = b[1] - a[1];
    let len_sq = vx * vx + vy * vy;
    let t = if len_sq > 0.0 {
        (((px - a[0]) * vx + (py - a[1]) * vy) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = px - (a[0] + vx * t);
    let dy = py - (a[1] + vy * t);
    dx * dx + dy * dy
}

fn distance_to_logo_px(sx: f32, sy: f32) -> f32 {
    let mut min_dist_sq = f32::MAX;
    for face in &LOGO_FACES {
        if point_in_polygon(sx, sy, face.poly) {
            return 0.0;
        }
        let len = face.poly.len();
        if len >= 2 {
            let mut prev = face.poly[len - 1];
            for &curr in face.poly {
                let d2 = dist_sq_to_segment(sx, sy, prev, curr);
                if d2 < min_dist_sq {
                    min_dist_sq = d2;
                }
                prev = curr;
            }
        }
    }
    min_dist_sq.sqrt() * SVG_TO_PX
}

fn render_logo_with_glow<G, S>(glow_at: G, shade_face: S) -> [u32; SIZE * SIZE]
where
    G: Fn(f32, f32) -> (f32, [f32; 3]),
    S: Fn(&LogoFace, f32, f32, f32, f32) -> [f32; 3],
{
    let mut pixels = [0u32; SIZE * SIZE];
    let inv_samples = 1.0 / (SAMPLES as f32);
    let inv_total = 1.0 / ((SAMPLES * SAMPLES) as f32);

    for (y, row) in pixels.as_chunks_mut::<SIZE>().0.iter_mut().enumerate() {
        let cy = (y as f32) + 0.5;
        for (x, pixel) in row.iter_mut().enumerate() {
            let cx = (x as f32) + 0.5;
            let (csx, csy) = px_to_svg(cx, cy);
            let dist_px = distance_to_logo_px(csx, csy);
            let edge_dist = cx.min(cy).min((SIZE as f32) - cx).min((SIZE as f32) - cy);
            let edge_fade = (edge_dist / 1.5).clamp(0.0, 1.0);
            let (glow_a, glow_rgb) = glow_at(dist_px, edge_fade);

            let mut sum_r = 0.0_f32;
            let mut sum_g = 0.0_f32;
            let mut sum_b = 0.0_f32;
            let mut sum_a = 0.0_f32;

            for sy_i in 0..SAMPLES {
                let py = (y as f32) + ((sy_i as f32) + 0.5) * inv_samples;
                for sx_i in 0..SAMPLES {
                    let px = (x as f32) + ((sx_i as f32) + 0.5) * inv_samples;
                    let (sx, sy) = px_to_svg(px, py);
                    for face in &LOGO_FACES {
                        if point_in_polygon(sx, sy, face.poly) {
                            let rgb = shade_face(face, px, py, sx, sy);
                            sum_r += rgb[0];
                            sum_g += rgb[1];
                            sum_b += rgb[2];
                            sum_a += 1.0;
                            break;
                        }
                    }
                }
            }

            let fg_a = sum_a * inv_total;
            let fg_pre_r = sum_r * inv_total;
            let fg_pre_g = sum_g * inv_total;
            let fg_pre_b = sum_b * inv_total;

            let inv_fg = 1.0 - fg_a;
            let out_a = fg_a + glow_a * inv_fg;
            if out_a > 0.0 {
                let out_r = (fg_pre_r + glow_rgb[0] * glow_a * inv_fg) / out_a;
                let out_g = (fg_pre_g + glow_rgb[1] * glow_a * inv_fg) / out_a;
                let out_b = (fg_pre_b + glow_rgb[2] * glow_a * inv_fg) / out_a;
                *pixel = pack_bgra(out_r, out_g, out_b, out_a);
            }
        }
    }
    pixels
}

fn render_full_logo() -> [u32; SIZE * SIZE] {
    render_logo_with_glow(
        |_dist_px, _edge_fade| (0.0, [0.0; 3]),
        |face, _px, _py, sx, sy| face.blue.sample(sx, sy),
    )
}

fn render_finished_burst_frame(frame: usize) -> [u32; SIZE * SIZE] {
    let denom = (FINISHED_BURST_FRAMES.saturating_sub(1)).max(1) as f32;
    let t = ((frame.min(FINISHED_BURST_FRAMES - 1)) as f32) / denom;

    // Pronounced golden-white completion flash peaking sharply at t = 0.16 and decaying cleanly
    // into the resolved pulse cycle by t = 1.0.
    let flash = if t < 0.16 {
        let u = t / 0.16;
        u * u * (3.0 - 2.0 * u)
    } else {
        let u = ((t - 0.16) / 0.78).clamp(0.0, 1.0);
        let inv = 1.0 - u;
        inv * inv
    };

    // Expanding luminous burst ring radiating outward from the cube edge during the opening flash.
    let ring_t = ((t - 0.04) / 0.68).clamp(0.0, 1.0);
    let ring_env = (4.0 * ring_t * (1.0 - ring_t)).clamp(0.0, 1.0);
    let ring_radius = 0.6 + 4.2 * ring_t;

    // Bold diagonal cyan/gold shimmer sweeping top-left (-1.20) -> bottom-right (+1.20).
    let sweep_t = ((t - 0.12) / 0.84).clamp(0.0, 1.0);
    let sweep_pos = -1.20 + 2.40 * sweep_t;
    let sweep_env = (4.0 * sweep_t * (1.0 - sweep_t)).clamp(0.0, 1.0);

    let glow_radius = 3.2 + 3.4 * flash;
    let glow_strength = 0.98 * flash;

    render_logo_with_glow(
        |dist_px, edge_fade| {
            let u = (1.0 - dist_px / glow_radius).clamp(0.0, 1.0);
            let base_halo_a = glow_strength * u * u;
            let glow_t = (dist_px / glow_radius).clamp(0.0, 1.0);
            let base_halo_rgb = lerp_rgb([255.0, 254.0, 232.0], [255.0, 200.0, 42.0], glow_t);

            let ring_w = (1.0 - (dist_px - ring_radius).abs() / 1.45).clamp(0.0, 1.0);
            let ring_a = 0.72 * ring_w * ring_w * ring_env;
            let ring_rgb = lerp_rgb([255.0, 252.0, 224.0], [108.0, 246.0, 255.0], ring_t);

            let glow_a = ((base_halo_a + ring_a).min(1.0) * edge_fade).clamp(0.0, 1.0);
            let glow_rgb = if base_halo_a + ring_a > 0.0 {
                let mix = ring_a / (base_halo_a + ring_a);
                lerp_rgb(base_halo_rgb, ring_rgb, mix)
            } else {
                base_halo_rgb
            };
            (glow_a, glow_rgb)
        },
        |face, px, py, sx, sy| {
            let base = face.blue.sample(sx, sy);
            let mut rgb = lerp_rgb(base, [255.0, 252.0, 224.0], 0.86 * flash);

            let diag = (px + py) / (SIZE as f32) - 1.0;
            let band_d = (diag - sweep_pos).abs();
            let shimmer_w = (1.0 - band_d / 0.44).clamp(0.0, 1.0);
            let shimmer = shimmer_w * shimmer_w * sweep_env;
            if shimmer > 0.0 {
                let shimmer_rgb = if diag > sweep_pos {
                    [56.0, 248.0, 255.0]
                } else {
                    [255.0, 198.0, 36.0]
                };
                rgb = lerp_rgb(rgb, shimmer_rgb, (0.86 * shimmer).clamp(0.0, 1.0));
            }

            let core_w = (1.0 - band_d / 0.20).clamp(0.0, 1.0);
            let core = core_w * core_w * sweep_env;
            if core > 0.0 {
                rgb = lerp_rgb(rgb, [255.0, 255.0, 242.0], (0.95 * core).clamp(0.0, 1.0));
            }
            rgb
        },
    )
}

fn render_finished_pulse_frame(frame: usize) -> [u32; SIZE * SIZE] {
    let pulse = FINISHED_PULSE[frame % FINISHED_PULSE_FRAMES];
    let lift = 0.30 * pulse;
    let glow_radius = 1.8 + 2.0 * pulse;
    let glow_strength = 0.06 + 0.48 * pulse;

    render_logo_with_glow(
        |dist_px, edge_fade| {
            let u = (1.0 - dist_px / glow_radius).clamp(0.0, 1.0);
            let glow_a = (glow_strength * u * u * edge_fade).clamp(0.0, 1.0);
            let glow_t = (dist_px / glow_radius).clamp(0.0, 1.0);
            let glow_rgb = lerp_rgb(
                [186.0 + 54.0 * pulse, 244.0, 255.0],
                [64.0, 186.0, 255.0],
                glow_t,
            );
            (glow_a, glow_rgb)
        },
        |face, _px, _py, sx, sy| {
            let base = face.blue.sample(sx, sy);
            lerp_rgb(base, [202.0, 246.0, 255.0], lift)
        },
    )
}

fn render_error_frame(frame: usize) -> [u32; SIZE * SIZE] {
    let pulse = ERROR_PULSE[frame % ERROR_FRAME_COUNT];
    let heat = 0.34 * pulse;
    let glow_radius = 3.2 + 2.0 * pulse;
    let glow_strength = 0.48 + 0.46 * pulse;

    render_logo_with_glow(
        |dist_px, edge_fade| {
            let u = (1.0 - dist_px / glow_radius).clamp(0.0, 1.0);
            let glow_a = (glow_strength * u * u * edge_fade).clamp(0.0, 1.0);
            let glow_t = (dist_px / glow_radius).clamp(0.0, 1.0);
            let glow_rgb = lerp_rgb(
                [255.0, 96.0 + 44.0 * pulse, 24.0 + 18.0 * pulse],
                [226.0, 32.0, 8.0],
                glow_t,
            );
            (glow_a, glow_rgb)
        },
        |face, _px, _py, sx, sy| {
            let base = face.error.sample(sx, sy);
            lerp_rgb(base, face.hot, heat)
        },
    )
}

fn edge_inset(self_progress: f32, neighbor: Option<usize>, active: &[ActiveCube; 5]) -> f32 {
    let Some(nb_idx) = neighbor else {
        return FACE_GAP;
    };
    let pair = self_progress.min(active[nb_idx].progress);
    let merge = ((pair - 0.80) / 0.20).clamp(0.0, 1.0);
    FACE_GAP * (1.0 - merge)
}

fn sample_cube_hit(
    idx: usize,
    active: &[ActiveCube; 5],
    sx: f32,
    sy: f32,
    iso_dx: f32,
    iso_dy: f32,
) -> Option<(f32, [f32; 3])> {
    let cube = active[idx];
    if !cube.visible {
        return None;
    }
    let spec = &ANIM_CUBES[idx];
    let [cx, cy, cz] = cube.pos;
    let grad_x = sx - cube.delta_svg[0];
    let grad_y = sy - cube.delta_svg[1];

    let mut best: Option<(f32, [f32; 3])> = None;

    // Top face (+Z): z = cz + 1
    {
        let z = cz + 1.0;
        let x = 0.5 * (iso_dy + 2.0 * z + iso_dx);
        let y = 0.5 * (iso_dy + 2.0 * z - iso_dx);
        let lx = x - cx;
        let ly = y - cy;
        let g_xn = edge_inset(cube.progress, spec.top_nb[0], active);
        let g_xp = edge_inset(cube.progress, spec.top_nb[1], active);
        let g_yn = edge_inset(cube.progress, spec.top_nb[2], active);
        let g_yp = edge_inset(cube.progress, spec.top_nb[3], active);
        if lx >= g_xn && lx <= 1.0 - g_xp && ly >= g_yn && ly <= 1.0 - g_yp {
            let depth = x + y + z;
            let rgb = LOGO_FACES[spec.top_face].blue.sample(grad_x, grad_y);
            best = Some((depth, rgb));
        }
    }

    // Left face (+Y): y = cy + 1
    {
        let y = cy + 1.0;
        let x = y + iso_dx;
        let z = 0.5 * (x + y - iso_dy);
        let lx = x - cx;
        let lz = z - cz;
        let g_xn = edge_inset(cube.progress, spec.left_nb[0], active);
        let g_xp = edge_inset(cube.progress, spec.left_nb[1], active);
        let g_zn = edge_inset(cube.progress, spec.left_nb[2], active);
        let g_zp = edge_inset(cube.progress, spec.left_nb[3], active);
        if lx >= g_xn && lx <= 1.0 - g_xp && lz >= g_zn && lz <= 1.0 - g_zp {
            let depth = x + y + z;
            if best.is_none_or(|(d, _)| depth > d) {
                let rgb = LOGO_FACES[spec.left_face].blue.sample(grad_x, grad_y);
                best = Some((depth, rgb));
            }
        }
    }

    // Right face (+X): x = cx + 1
    {
        let x = cx + 1.0;
        let y = x - iso_dx;
        let z = 0.5 * (x + y - iso_dy);
        let ly = y - cy;
        let lz = z - cz;
        let g_yn = edge_inset(cube.progress, spec.right_nb[0], active);
        let g_yp = edge_inset(cube.progress, spec.right_nb[1], active);
        let g_zn = edge_inset(cube.progress, spec.right_nb[2], active);
        let g_zp = edge_inset(cube.progress, spec.right_nb[3], active);
        if ly >= g_yn && ly <= 1.0 - g_yp && lz >= g_zn && lz <= 1.0 - g_zp {
            let depth = x + y + z;
            if best.is_none_or(|(d, _)| depth > d) {
                let rgb = LOGO_FACES[spec.right_face].blue.sample(grad_x, grad_y);
                best = Some((depth, rgb));
            }
        }
    }

    best
}

fn cube_progress_at_frame(cube_idx: usize, frame: usize) -> f32 {
    let start = (cube_idx * WORKING_FRAMES_PER_CUBE) as f32;
    let span = WORKING_FRAMES_PER_CUBE as f32;
    (((frame as f32) - start) / span).clamp(0.0, 1.0)
}

fn quadratic_ease_out(progress: f32) -> f32 {
    let remain = 1.0 - progress.clamp(0.0, 1.0);
    1.0 - remain * remain
}

fn active_cubes_for_frame(frame: usize) -> [ActiveCube; 5] {
    let mut active = [ActiveCube {
        pos: [0.0; 3],
        delta_svg: [0.0; 2],
        progress: 0.0,
        visible: false,
    }; 5];

    for (idx, (slot, spec)) in active.iter_mut().zip(ANIM_CUBES.iter()).enumerate() {
        let p = cube_progress_at_frame(idx, frame);
        if p <= 0.0 {
            continue;
        }
        let eased = quadratic_ease_out(p);
        let remain = 1.0 - eased;
        let dx = spec.offset[0] * remain;
        let dy = spec.offset[1] * remain;
        let dz = spec.offset[2] * remain;
        slot.pos = [spec.target[0] + dx, spec.target[1] + dy, spec.target[2] + dz];
        slot.delta_svg = [
            (dx - dy) * ISO_UX,
            (dx + dy - 2.0 * dz) * ISO_VY,
        ];
        slot.progress = p;
        slot.visible = true;
    }

    active
}

fn render_working_frame(frame: usize) -> [u32; SIZE * SIZE] {
    let active = active_cubes_for_frame(frame);
    let mut pixels = [0u32; SIZE * SIZE];
    let inv_samples = 1.0 / (SAMPLES as f32);
    let inv_total = 1.0 / ((SAMPLES * SAMPLES) as f32);

    for (y, row) in pixels.as_chunks_mut::<SIZE>().0.iter_mut().enumerate() {
        for (x, pixel) in row.iter_mut().enumerate() {
            let mut sum_r = 0.0_f32;
            let mut sum_g = 0.0_f32;
            let mut sum_b = 0.0_f32;
            let mut sum_a = 0.0_f32;

            for sy_i in 0..SAMPLES {
                let py = (y as f32) + ((sy_i as f32) + 0.5) * inv_samples;
                for sx_i in 0..SAMPLES {
                    let px = (x as f32) + ((sx_i as f32) + 0.5) * inv_samples;
                    let (sx, sy) = px_to_svg(px, py);
                    let iso_dx = (sx - SVG_CX) / ISO_UX;
                    let iso_dy = (sy - SVG_CY) / ISO_VY;

                    let mut front: Option<(f32, [f32; 3])> = None;
                    for i in 0..ANIM_CUBES.len() {
                        if let Some((depth, rgb)) = sample_cube_hit(i, &active, sx, sy, iso_dx, iso_dy)
                            && front.is_none_or(|(d, _)| depth > d)
                        {
                            front = Some((depth, rgb));
                        }
                    }

                    if let Some((_, rgb)) = front {
                        sum_r += rgb[0];
                        sum_g += rgb[1];
                        sum_b += rgb[2];
                        sum_a += 1.0;
                    }
                }
            }

            if sum_a > 0.0 {
                *pixel = pack_bgra(sum_r / sum_a, sum_g / sum_a, sum_b / sum_a, sum_a * inv_total);
            }
        }
    }
    pixels
}

const ICO_HEADER_BYTES: usize = 40;
const ICO_XOR_BYTES: usize = SIZE * SIZE * 4;
const ICO_MASK_STRIDE: usize = SIZE.div_ceil(32) * 4;
const ICO_AND_BYTES: usize = SIZE * ICO_MASK_STRIDE;
const ICO_DIB_BYTES: usize = ICO_HEADER_BYTES + ICO_XOR_BYTES + ICO_AND_BYTES;

fn rgba_to_hicon(bgra: &[u32; SIZE * SIZE]) -> HICON {
    // Encode a standard 32-bpp bottom-up ICO DIB plus 1-bit AND transparency mask, matching the
    // static executable icon (`assets/icons/app/shared/source/windows_ico.rs`), so Windows renders
    // true per-pixel transparency with no opaque background square.
    let mut dib = [0u8; ICO_DIB_BYTES];
    dib[0..4].copy_from_slice(&40u32.to_le_bytes()); // biSize
    dib[4..8].copy_from_slice(&(SIZE as i32).to_le_bytes()); // biWidth
    dib[8..12].copy_from_slice(&((SIZE * 2) as i32).to_le_bytes()); // biHeight (XOR + AND)
    dib[12..14].copy_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib[14..16].copy_from_slice(&32u16.to_le_bytes()); // biBitCount

    let (header_and_xor, and_slice) = dib.split_at_mut(ICO_HEADER_BYTES + ICO_XOR_BYTES);
    let xor_slice = &mut header_and_xor[ICO_HEADER_BYTES..];

    for (dst_row, src_row) in xor_slice
        .as_chunks_mut::<{ SIZE * 4 }>()
        .0
        .iter_mut()
        .zip(bgra.as_chunks::<SIZE>().0.iter().rev())
    {
        for (dst_px, &src_px) in dst_row.as_chunks_mut::<4>().0.iter_mut().zip(src_row.iter()) {
            *dst_px = src_px.to_le_bytes();
        }
    }

    for (dst_mask_row, src_row) in and_slice
        .as_chunks_mut::<ICO_MASK_STRIDE>()
        .0
        .iter_mut()
        .zip(bgra.as_chunks::<SIZE>().0.iter().rev())
    {
        for (x, &px) in src_row.iter().enumerate() {
            if (px >> 24) == 0 {
                dst_mask_row[x / 8] |= 0x80 >> (x % 8);
            }
        }
    }

    // SAFETY: `dib` is a self-contained `SIZE x SIZE` 32-bpp `RT_ICON` DIB image;
    // `CreateIconFromResourceEx` reads within `dib.len()` and returns an owned `HICON`.
    unsafe {
        CreateIconFromResourceEx(
            dib.as_ptr(),
            dib.len() as u32,
            1,
            0x0003_0000,
            SIZE as i32,
            SIZE as i32,
            LR_DEFAULTCOLOR,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count_opaque(pixels: &[u32; SIZE * SIZE]) -> usize {
        pixels.iter().filter(|&&p| (p >> 24) > 128).count()
    }

    #[test]
    fn full_logo_renders_transparent_blue_solidcraft_cube() {
        let pixels = render_full_logo();
        // Corners outside the hexagon are fully transparent.
        assert_eq!(pixels[0] >> 24, 0);
        assert_eq!(pixels[SIZE - 1] >> 24, 0);
        assert_eq!(pixels[SIZE * (SIZE - 1)] >> 24, 0);
        assert_eq!(pixels[SIZE * SIZE - 1] >> 24, 0);

        let opaque = count_opaque(&pixels);
        assert!(opaque > 250 && opaque < 700, "unexpected logo pixel coverage: {opaque}");

        // Sampled opaque pixels are SolidCraft blue (blue channel exceeds red).
        let blue_pixels = pixels
            .iter()
            .filter(|&&p| {
                let [b, _g, r, a] = p.to_le_bytes();
                a > 128 && b > r
            })
            .count();
        assert_eq!(blue_pixels, opaque);
    }

    #[test]
    fn working_animation_slides_cubes_sequentially_from_offscreen_quadratically() {
        // Every cube spawns strictly outside the 32x32 canvas so it slides in rather than popping in.
        let iso_ux_px = ISO_UX * SVG_TO_PX;
        let iso_vy_px = ISO_VY * SVG_TO_PX;
        for (idx, spec) in ANIM_CUBES.iter().enumerate() {
            let cx = spec.target[0] + spec.offset[0];
            let cy = spec.target[1] + spec.offset[1];
            let cz = spec.target[2] + spec.offset[2];
            let px_min = HALF_SIZE + (cx - cy - 1.0) * iso_ux_px;
            let px_max = HALF_SIZE + (cx - cy + 1.0) * iso_ux_px;
            let py_min = HALF_SIZE + (cx + cy - 2.0 * cz - 2.0) * iso_vy_px;
            let py_max = HALF_SIZE + (cx + cy - 2.0 * cz + 2.0) * iso_vy_px;
            let offscreen =
                px_min >= SIZE as f32 || px_max <= 0.0 || py_min >= SIZE as f32 || py_max <= 0.0;
            assert!(
                offscreen,
                "cube {idx} spawn bbox [{px_min}..{px_max}, {py_min}..{py_max}] overlaps 32x32 canvas"
            );
        }

        // At most one cube is actively sliding at any frame (sequential, never simultaneous).
        for frame in 0..WORKING_MOVE_FRAMES {
            let moving = (0..ANIM_CUBES.len())
                .filter(|&i| {
                    let p = cube_progress_at_frame(i, frame);
                    p > 0.0 && p < 1.0
                })
                .count();
            assert!(moving <= 1, "frame {frame} had {moving} cubes moving simultaneously");
        }

        // Quadratic ease-out: 1 - (1 - p)^2.
        assert!((quadratic_ease_out(0.0) - 0.0).abs() < 1e-6);
        assert!((quadratic_ease_out(0.5) - 0.75).abs() < 1e-6);
        assert!((quadratic_ease_out(1.0) - 1.0).abs() < 1e-6);

        // Frame 0 is blank (cube 0 spawns off-screen); frame 1 already shows cube 0 entering;
        // coverage grows as each cube lands, and the final move frame closely matches the full logo.
        let frame0 = count_opaque(&render_working_frame(0));
        let frame1 = count_opaque(&render_working_frame(1));
        let after_cube0 = count_opaque(&render_working_frame(WORKING_FRAMES_PER_CUBE));
        let after_cube2 = count_opaque(&render_working_frame(WORKING_FRAMES_PER_CUBE * 3));
        let last_move = count_opaque(&render_working_frame(WORKING_MOVE_FRAMES - 1));
        let full = count_opaque(&render_full_logo());

        assert_eq!(frame0, 0, "frame 0 should start blank with cube 0 off-screen");
        assert!(frame1 > 0, "cube 0 should start entering from off-screen on frame 1");
        assert!(
            frame1 < after_cube0 && after_cube0 < after_cube2 && after_cube2 < last_move,
            "coverage should grow across sequential slides: {frame1} < {after_cube0} < {after_cube2} < {last_move}"
        );
        assert!(
            (last_move as i32 - full as i32).abs() < 80,
            "final stacking frame ({last_move}) should closely match full logo ({full})"
        );
    }

    #[test]
    fn working_pause_is_exactly_half_of_slide_duration_and_tracks_slide_timer() {
        assert_eq!(CUBE_SLIDE_DURATION, Duration::from_millis(500));
        assert_eq!(WORKING_SLIDE_DURATION, Duration::from_millis(2500));
        assert_eq!(WORKING_PAUSE_DURATION, Duration::from_millis(1250));
        assert_eq!(WORKING_PAUSE_DURATION * 2, WORKING_SLIDE_DURATION);

        // Pause duration stays exactly half of the full slide duration for any slide timer value.
        for slide_ms in [200u64, 350, 500, 750, 1000] {
            let slide = working_slide_duration(Duration::from_millis(slide_ms));
            let pause = working_pause_duration(slide);
            assert_eq!(pause * 2, slide, "pause must equal half of slide duration for {slide_ms}ms");
        }

        // State machine steps through moving frames at WORKING_FRAME_INTERVAL, holds the completed
        // logo for WORKING_PAUSE_DURATION, then wraps back to 0.
        assert_eq!(VisualMode::Working.step_duration(0), WORKING_FRAME_INTERVAL);
        assert_eq!(
            VisualMode::Working.step_duration(WORKING_MOVE_FRAMES - 1),
            WORKING_FRAME_INTERVAL
        );
        assert_eq!(VisualMode::Working.step_duration(WORKING_STILL_FRAME), WORKING_PAUSE_DURATION);
        assert_eq!(VisualMode::Working.next_frame(WORKING_MOVE_FRAMES - 1), WORKING_STILL_FRAME);
        assert_eq!(VisualMode::Working.next_frame(WORKING_STILL_FRAME), WORKING_START_FRAME);
        assert_eq!(VisualMode::Working.ac_resume_frame(), WORKING_START_FRAME);
    }

    #[test]
    fn hicon_preserves_transparent_background_with_no_opaque_box() {
        use windows_sys::Win32::Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
            DIB_RGB_COLORS, DeleteDC, DeleteObject, SelectObject,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{DI_NORMAL, DrawIconEx};

        const BG_MAGENTA: u32 = u32::from_le_bytes([0xFF, 0x00, 0xFF, 0xFF]);

        let draw_over_magenta = |icon: HICON| -> [u32; SIZE * SIZE] {
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: SIZE as i32,
                    biHeight: -(SIZE as i32), // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [Default::default()],
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let mut out = [0u32; SIZE * SIZE];
            unsafe {
                let hdc = CreateCompatibleDC(std::ptr::null_mut());
                assert!(!hdc.is_null());
                let dib = CreateDIBSection(
                    hdc,
                    &bmi,
                    DIB_RGB_COLORS,
                    &mut bits,
                    std::ptr::null_mut(),
                    0,
                );
                assert!(!dib.is_null() && !bits.is_null());
                let old = SelectObject(hdc, dib);
                let slice = std::slice::from_raw_parts_mut(bits.cast::<u32>(), SIZE * SIZE);
                slice.fill(BG_MAGENTA);
                let ok = DrawIconEx(
                    hdc,
                    0,
                    0,
                    icon,
                    SIZE as i32,
                    SIZE as i32,
                    0,
                    std::ptr::null_mut(),
                    DI_NORMAL,
                );
                assert_ne!(ok, 0, "DrawIconEx failed");
                out.copy_from_slice(slice);
                SelectObject(hdc, old);
                DeleteObject(dib);
                DeleteDC(hdc);
            }
            out
        };

        let mut avatar = TaskbarAvatar::new();
        avatar.ensure_icons_for_mode(VisualMode::Working);
        avatar.ensure_icons_for_mode(VisualMode::Finished);

        // 1. Static full logo: transparent corners leave magenta untouched, interior is blue.
        let still_out = draw_over_magenta(avatar.icon_still.unwrap());
        for corner in [0, SIZE - 1, SIZE * (SIZE - 1), SIZE * SIZE - 1] {
            let [b, g, r, _] = still_out[corner].to_le_bytes();
            assert_eq!([b, g, r], [0xFF, 0x00, 0xFF], "still icon corner {corner} was not transparent");
        }
        let drawn_blue = still_out
            .iter()
            .filter(|&&px| {
                let [b, g, r, _] = px.to_le_bytes();
                b > 120 && r < 100 && g > 40
            })
            .count();
        assert!(drawn_blue > 200, "expected blue logo pixels drawn over background, got {drawn_blue}");

        // 2. Frame 0 (all cubes off-screen): every single pixel leaves magenta untouched.
        let blank_out = draw_over_magenta(avatar.frames_working[0]);
        for (i, &px) in blank_out.iter().enumerate() {
            let [b, g, r, _] = px.to_le_bytes();
            assert_eq!([b, g, r], [0xFF, 0x00, 0xFF], "blank frame pixel {i} painted a background");
        }

        // 3. Mid-slide working frame: transparent corners leave magenta untouched.
        let mid_out = draw_over_magenta(avatar.frames_working[WORKING_FRAMES_PER_CUBE * 2 + 4]);
        for corner in [0, SIZE - 1, SIZE * (SIZE - 1), SIZE * SIZE - 1] {
            let [b, g, r, _] = mid_out[corner].to_le_bytes();
            assert_eq!([b, g, r], [0xFF, 0x00, 0xFF], "working frame corner {corner} painted a background");
        }

        // 4. Peak completion burst & pulse frames: transparent corners leave magenta untouched.
        for icon in [avatar.frames_finished[3], avatar.frames_finished[FINISHED_STILL_FRAME]] {
            let out = draw_over_magenta(icon);
            for corner in [0, SIZE - 1, SIZE * (SIZE - 1), SIZE * SIZE - 1] {
                let [b, g, r, _] = out[corner].to_le_bytes();
                assert_eq!([b, g, r], [0xFF, 0x00, 0xFF], "finished frame corner {corner} painted a background");
            }
        }
    }

    #[test]
    fn finished_burst_flashes_golden_white_and_sweeps_diagonally_then_pulses() {
        let full = render_full_logo();
        let flash_peak = render_finished_burst_frame(3);
        let sweep_mid = render_finished_burst_frame(FINISHED_BURST_FRAMES / 2);
        let pulse_trough = render_finished_pulse_frame(0);
        let pulse_peak = render_finished_pulse_frame(FINISHED_PULSE_FRAMES / 2);

        // Corners stay transparent across burst and pulse frames.
        for frame in [&flash_peak, &sweep_mid, &pulse_trough, &pulse_peak] {
            assert_eq!(frame[0] >> 24, 0);
            assert_eq!(frame[SIZE - 1] >> 24, 0);
            assert_eq!(frame[SIZE * (SIZE - 1)] >> 24, 0);
            assert_eq!(frame[SIZE * SIZE - 1] >> 24, 0);
        }

        // Flash peak strongly brightens the logo and adds a pronounced golden halo.
        let sum_luma = |px: &[u32; SIZE * SIZE]| -> u64 {
            px.iter()
                .map(|&p| {
                    let [b, g, r, a] = p.to_le_bytes();
                    (u64::from(r) + u64::from(g) + u64::from(b)) * u64::from(a)
                })
                .sum()
        };
        assert!(sum_luma(&flash_peak) > sum_luma(&full));
        assert!(sum_luma(&pulse_peak) > sum_luma(&pulse_trough));
        assert!(sum_luma(&pulse_peak) > sum_luma(&full));

        let halo_pixels = flash_peak
            .iter()
            .zip(full.iter())
            .filter(|&(&b, &f)| (f >> 24) == 0 && (b >> 24) > 20)
            .count();
        assert!(halo_pixels > 50, "expected pronounced golden burst halo, got {halo_pixels} px");

        let pulse_halo = pulse_peak
            .iter()
            .zip(full.iter())
            .filter(|&(&b, &f)| (f >> 24) == 0 && (b >> 24) > 15)
            .count();
        assert!(pulse_halo > 20, "expected subtle breathing halo on pulse peak, got {pulse_halo} px");

        // Diagonal shimmer moves across the icon: the brightness-lift center-of-mass along (x + y)
        // shifts from top-left on the early sweep toward bottom-right on the late sweep.
        let lift_center = |frame: &[u32; SIZE * SIZE]| -> f64 {
            let mut weighted = 0.0f64;
            let mut total = 0.0f64;
            for y in 0..SIZE {
                for x in 0..SIZE {
                    let idx = y * SIZE + x;
                    let [fb, fg, fr, fa] = full[idx].to_le_bytes();
                    if fa < 128 {
                        continue;
                    }
                    let [sb, sg, sr, _] = frame[idx].to_le_bytes();
                    let lift = (i64::from(sr) - i64::from(fr))
                        + (i64::from(sg) - i64::from(fg))
                        + (i64::from(sb) - i64::from(fb));
                    if lift > 0 {
                        let w = lift as f64;
                        weighted += w * ((x + y) as f64);
                        total += w;
                    }
                }
            }
            weighted / total.max(1.0)
        };
        let early_center = lift_center(&render_finished_burst_frame(7));
        let late_center = lift_center(&render_finished_burst_frame(15));
        assert!(
            early_center < late_center,
            "shimmer should sweep from top-left to bottom-right: {early_center:.2} vs {late_center:.2}"
        );

        // State machine steps through the burst at FINISHED_BURST_INTERVAL, then loops the gentle
        // pulse frames at FINISHED_PULSE_INTERVAL until user interaction dismisses Finished.
        assert!(VisualMode::Finished.is_animated());
        assert_eq!(VisualMode::Finished.step_duration(0), FINISHED_BURST_INTERVAL);
        assert_eq!(
            VisualMode::Finished.step_duration(FINISHED_BURST_FRAMES - 1),
            FINISHED_BURST_INTERVAL
        );
        assert_eq!(VisualMode::Finished.step_duration(FINISHED_BURST_FRAMES), FINISHED_PULSE_INTERVAL);
        assert_eq!(VisualMode::Finished.next_frame(FINISHED_BURST_FRAMES - 1), FINISHED_BURST_FRAMES);
        assert_eq!(VisualMode::Finished.next_frame(FINISHED_TOTAL_FRAMES - 1), FINISHED_BURST_FRAMES);
        assert_eq!(VisualMode::Finished.ac_resume_frame(), FINISHED_BURST_FRAMES);
    }

    #[test]
    fn transitions_and_taskbar_progress_map_all_states_cleanly() {
        // Listening / Waiting / Idle stay calm; Planning / Building animate Working.
        let m_listen = VisualMode::for_transition(
            AgentAvatarState::Disconnected,
            VisualMode::Disconnected,
            AgentAvatarState::Listening,
        );
        assert_eq!(m_listen, VisualMode::Idle);
        assert_eq!(m_listen.taskbar_progress(), TaskbarProgressState::None);

        let m_plan = VisualMode::for_transition(
            AgentAvatarState::Listening,
            m_listen,
            AgentAvatarState::Planning,
        );
        assert_eq!(m_plan, VisualMode::Working);
        assert_eq!(m_plan.taskbar_progress(), TaskbarProgressState::Indeterminate);

        let m_build = VisualMode::for_transition(
            AgentAvatarState::Planning,
            m_plan,
            AgentAvatarState::Building,
        );
        assert_eq!(m_build, VisualMode::Working);
        assert_eq!(m_build.taskbar_progress(), TaskbarProgressState::Indeterminate);

        // Waiting for user approval pauses calmly without triggering Finished.
        let m_waiting = VisualMode::for_transition(
            AgentAvatarState::Building,
            m_build,
            AgentAvatarState::Waiting,
        );
        assert_eq!(m_waiting, VisualMode::Idle);
        assert_eq!(m_waiting.taskbar_progress(), TaskbarProgressState::None);

        // Finishing active work (Planning/Building -> Listening) enters Finished (TBPF_NORMAL 100/100).
        let m_done_from_build = VisualMode::for_transition(
            AgentAvatarState::Building,
            m_build,
            AgentAvatarState::Listening,
        );
        assert_eq!(m_done_from_build, VisualMode::Finished);
        assert_eq!(m_done_from_build.taskbar_progress(), TaskbarProgressState::Complete);

        let m_done_from_plan = VisualMode::for_transition(
            AgentAvatarState::Planning,
            m_plan,
            AgentAvatarState::Listening,
        );
        assert_eq!(m_done_from_plan, VisualMode::Finished);

        // Quiet timeout (Listening -> Idle) preserves Finished until user interaction acknowledges it.
        let m_still_done = VisualMode::for_transition(
            AgentAvatarState::Listening,
            m_done_from_build,
            AgentAvatarState::Idle,
        );
        assert_eq!(m_still_done, VisualMode::Finished);
        assert_eq!(m_still_done.taskbar_progress(), TaskbarProgressState::Complete);

        // Next working state resumes Working; Disconnected clears progress.
        let m_resume = VisualMode::for_transition(
            AgentAvatarState::Listening,
            m_done_from_build,
            AgentAvatarState::Planning,
        );
        assert_eq!(m_resume, VisualMode::Working);
        assert_eq!(m_resume.taskbar_progress(), TaskbarProgressState::Indeterminate);

        // Idle entered from Working (never finished active work) or after acknowledgment clears progress.
        let m_idle = VisualMode::for_transition(
            AgentAvatarState::Listening,
            m_listen,
            AgentAvatarState::Idle,
        );
        assert_eq!(m_idle, VisualMode::Idle);
        assert_eq!(m_idle.taskbar_progress(), TaskbarProgressState::None);

        let m_disc = VisualMode::for_transition(
            AgentAvatarState::Idle,
            m_still_done,
            AgentAvatarState::Disconnected,
        );
        assert_eq!(m_disc, VisualMode::Disconnected);
        assert_eq!(m_disc.taskbar_progress(), TaskbarProgressState::None);

        // Error maps to TBPF_ERROR 100/100.
        let m_err = VisualMode::for_transition(
            AgentAvatarState::Building,
            m_build,
            AgentAvatarState::Error,
        );
        assert_eq!(m_err, VisualMode::Error);
        assert_eq!(m_err.taskbar_progress(), TaskbarProgressState::Error);
    }

    #[test]
    fn finished_pulses_until_interacted_then_rests_at_idle() {
        struct NoWindow;
        impl HasWindowHandle for NoWindow {
            fn window_handle(
                &self,
            ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
                Err(raw_window_handle::HandleError::Unavailable)
            }
        }

        let win = NoWindow;
        let mut avatar = TaskbarAvatar::new();
        avatar.set_state(&win, AgentAvatarState::Building);
        assert!(!avatar.is_finished());

        // Completing work enters Finished and stays Finished across the Listening -> Idle timeout.
        avatar.set_state(&win, AgentAvatarState::Listening);
        assert!(avatar.is_finished());
        avatar.set_state(&win, AgentAvatarState::Idle);
        assert!(avatar.is_finished());

        // User interaction dismisses Finished and rests at the calm standard Idle icon.
        avatar.acknowledge_interaction(&win);
        assert!(!avatar.is_finished());
        assert_eq!(avatar.mode, VisualMode::Idle);
        assert_eq!(avatar.current_icon(), avatar.icon_still);
        assert!(avatar.tick(&win).is_none());

        // User interaction also dismisses Error and stays calm even if Error is polled again.
        avatar.set_state(&win, AgentAvatarState::Error);
        assert!(avatar.is_error());
        avatar.acknowledge_interaction(&win);
        assert!(!avatar.is_error());
        assert_eq!(avatar.mode, VisualMode::Idle);
        avatar.set_state(&win, AgentAvatarState::Error);
        assert_eq!(avatar.mode, VisualMode::Idle);

        // Next completed work cycle triggers Finished again.
        avatar.set_state(&win, AgentAvatarState::Planning);
        assert_eq!(avatar.mode, VisualMode::Working);
        avatar.set_state(&win, AgentAvatarState::Listening);
        assert!(avatar.is_finished());
    }

    #[test]
    fn taskbar_progress_com_initializes_and_drops_cleanly() {
        // Verifies COM CoInitializeEx + CoCreateInstance(ITaskbarList3) + HrInit + Drop cleanup
        // never panics or leaks on Windows.
        let progress = TaskbarProgress::try_init();
        drop(progress);
    }

    #[test]
    fn error_animation_glows_and_pulses_red_orange() {
        let full = render_full_logo();
        let trough = render_error_frame(0);
        let peak = render_error_frame(ERROR_STILL_FRAME);

        // Peak frame has higher total red-orange brightness and alpha than trough frame.
        let sum_red = |px: &[u32; SIZE * SIZE]| -> u64 {
            px.iter()
                .map(|&p| {
                    let [_b, _g, r, a] = p.to_le_bytes();
                    u64::from(r) * u64::from(a)
                })
                .sum()
        };
        assert!(sum_red(&peak) > sum_red(&trough));

        // Opaque logo pixels are red-orange (red exceeds blue).
        let red_orange = peak
            .iter()
            .filter(|&&p| {
                let [b, _g, r, a] = p.to_le_bytes();
                a > 128 && r > b
            })
            .count();
        assert!(red_orange > count_opaque(&full));

        // Glow extends softly beyond the solid logo silhouette.
        let halo_pixels = peak
            .iter()
            .zip(full.iter())
            .filter(|&(&e, &f)| (f >> 24) == 0 && (e >> 24) > 20)
            .count();
        assert!(halo_pixels > 40, "expected visible red-orange outer glow, got {halo_pixels} halo px");
    }

    #[test]
    fn avatar_builds_valid_hicons_and_battery_uses_still_frame() {
        let mut avatar = TaskbarAvatar::new();
        assert!(avatar.icon_still.is_none());
        assert!(avatar.frames_working.is_empty());
        assert!(avatar.frames_finished.is_empty());
        assert!(avatar.frames_error.is_empty());

        avatar.ensure_icons_for_mode(VisualMode::Working);
        avatar.ensure_icons_for_mode(VisualMode::Finished);
        avatar.ensure_icons_for_mode(VisualMode::Error);

        assert!(!avatar.icon_still.unwrap().is_null());
        assert_eq!(avatar.frames_working.len(), WORKING_MOVE_FRAMES);
        assert!(avatar.frames_working.iter().all(|icon| !icon.is_null()));
        assert_eq!(avatar.frames_finished.len(), FINISHED_TOTAL_FRAMES);
        assert!(avatar.frames_finished.iter().all(|icon| !icon.is_null()));
        assert_eq!(avatar.frames_error.len(), ERROR_FRAME_COUNT);
        assert!(avatar.frames_error.iter().all(|icon| !icon.is_null()));

        assert_eq!(AgentAvatarState::Listening.visual_mode(), VisualMode::Idle);
        assert_eq!(AgentAvatarState::Waiting.visual_mode(), VisualMode::Idle);
        assert_eq!(AgentAvatarState::Planning.visual_mode(), VisualMode::Working);
        assert_eq!(AgentAvatarState::Building.visual_mode(), VisualMode::Working);
        assert_eq!(AgentAvatarState::Idle.visual_mode(), VisualMode::Idle);
        assert_eq!(AgentAvatarState::Disconnected.visual_mode(), VisualMode::Disconnected);
        assert_eq!(AgentAvatarState::Error.visual_mode(), VisualMode::Error);
        assert!(!VisualMode::Idle.is_animated());
        assert!(!VisualMode::Disconnected.is_animated());
    }
}
