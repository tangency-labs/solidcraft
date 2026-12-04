//! A lost graphics device on our own window runner (`own_runner`): instead of closing and
//! starting again (`device_lost`, what eframe's runner still does), the app asks the runner for a
//! new device for the same windows (`solidcraft_window_gpu::recovery`) and builds the 3D view's
//! pipelines, the blur and the pictures on it again, the same way it did at the start. The
//! designs, their undo history, the selection and every open dialog stay as they were: nothing of
//! the app is made again, only what lived on the device.
//!
//! After `SOFTWARE_AFTER` (`solidcraft_window_gpu::recovery`) losses in one session the new
//! device is the software renderer's, which doesn't depend on the graphics driver. When no device
//! can be made at all, or the device is lost before the app is up, it closes and starts again as
//! before.

use solidcraft_window_gpu::recovery::{AfterLoss, DeviceReset, after_loss};

/// What a new device's setup needs, as the start had it (`gpu_setup`).
#[derive(Clone, Copy, Debug, Default)]
pub struct Inputs {
    pub safe: bool,
    /// Safe mode was asked for (or follows failed starts): the saved anti-aliasing choice is not
    /// read. Automatic safe graphics (`safe` alone) keeps it.
    pub safe_mode: bool,
    pub cpu_renderer: bool,
}

/// The app's side of recovering a lost device.
#[derive(Default)]
pub struct Recovery {
    /// The runner's request handle; `None` on eframe's runner, which can't make a new device.
    pub reset: Option<DeviceReset>,
    /// Makes the software renderer's device setup (`wgpu_options(true, ..)`), for the fallback;
    /// made only when a device is lost.
    pub software: Option<fn() -> eframe::egui_wgpu::WgpuConfiguration>,
    pub inputs: Inputs,
    /// Devices lost this session.
    pub losses: u32,
    /// The session draws on the software renderer now (chosen at the start, or after losses).
    pub on_software: bool,
    /// The lost device's watch, kept until its replacement is up: with no replacement, the app
    /// closes and starts again through it as before.
    pub lost: Option<crate::LostWatch>,
    /// The new device's 3D view setup, still to run (`view_step`).
    pub setup: Option<crate::GpuSetup>,
    /// The last loss switched the session to the software renderer.
    pub switched: bool,
}

impl Recovery {
    /// A new device can be asked for.
    pub fn available(&self) -> bool {
        self.reset.is_some()
    }

    /// The device was lost: ask for a new one, on the software renderer after `SOFTWARE_AFTER`
    /// losses. Returns whether the new one is the software renderer's.
    pub fn lost(&mut self) -> bool {
        self.losses = self.losses.saturating_add(1);
        let software = after_loss(self.losses, self.on_software) == AfterLoss::Software;
        if software {
            self.on_software = true;
        }
        self.switched = software;
        if let Some(reset) = &self.reset {
            let fallback = self.software.map(|make| make());
            reset.request(if software { fallback.clone() } else { None }, fallback);
        }
        software
    }

    /// What the user is told once a new device draws.
    pub fn message(&self, software: bool) -> String {
        let mut text = solidcraft_ui_egui::tr!("graphics.device_replaced").to_string();
        if software {
            text.push(' ');
            text.push_str(solidcraft_ui_egui::tr!("graphics.device_replaced_software"));
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_window_gpu::recovery::SOFTWARE_AFTER;

    /// Each loss asks the runner for a new device; the third asks for the software renderer, and a
    /// session already on it is made again on it.
    #[test]
    fn each_loss_asks_for_a_new_device_and_the_third_for_software() {
        let reset = DeviceReset::default();
        let mut recovery =
            Recovery { reset: Some(reset.clone()), software: Some(eframe::egui_wgpu::WgpuConfiguration::default), ..Default::default() };
        for loss in 1..SOFTWARE_AFTER {
            assert!(!recovery.lost(), "loss {loss}");
            let request = reset.take();
            assert!(
                request.as_ref().is_some_and(|r| r.config.is_none() && r.fallback.is_some()),
                "loss {loss}: the same device setup, software as fallback"
            );
        }
        assert!(recovery.lost(), "the third loss");
        assert!(reset.take().is_some_and(|r| r.config.is_some()));
        assert!(recovery.message(true).len() > recovery.message(false).len());
        assert!(!recovery.lost(), "already on software: made again there");
        assert!(reset.take().is_some_and(|r| r.config.is_none()));
    }

    #[test]
    fn eframes_runner_cannot_recover() {
        let mut recovery = Recovery::default();
        assert!(!recovery.available());
        recovery.lost();
        assert_eq!(recovery.losses, 1);
    }
}
