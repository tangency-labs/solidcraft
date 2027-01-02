//! A lost graphics device on our own window runner (`own_runner`): instead of closing and
//! starting again (`device_lost`), the app asks the runner for a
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
    /// The runner's request handle; `None` once no new device could be made.
    pub reset: Option<DeviceReset>,
    /// Makes the software renderer's device setup (`wgpu_options(true, ..)`), for the fallback;
    /// made only when a device is lost.
    pub software: Option<fn() -> eframe::egui_wgpu::WgpuConfiguration>,
    pub inputs: Inputs,
    /// Devices lost this session.
    pub losses: u32,
    /// The last one came from a lack of memory, not from the driver.
    pub out_of_memory: bool,
    /// The lost device's watch, kept until its replacement is up: with no replacement, the app
    /// closes and starts again through it as before.
    pub lost: Option<crate::LostWatch>,
    /// The new device's 3D view setup, still to run (`view_step`).
    pub setup: Option<crate::GpuSetup>,
}

impl Recovery {
    /// A new device can be asked for.
    pub fn available(&self) -> bool {
        self.reset.is_some()
    }

    // A fallback on an earlier loss does not change the launch configuration.
    // Ask explicitly on every loss from the third on, unless the launch already chose software.
    fn software_after_losses(&self) -> bool {
        after_loss(self.losses, self.inputs.cpu_renderer) == AfterLoss::Software
    }

    /// Ask for a replacement. Returns whether the request calls for software rendering.
    pub fn lost(&mut self) -> bool {
        self.losses = self.losses.saturating_add(1);
        let software = self.software_after_losses();
        if let Some(reset) = &self.reset {
            let fallback = self.software.map(|make| make());
            reset.request(if software { fallback.clone() } else { None }, fallback);
        }
        software || self.inputs.cpu_renderer
    }

    /// The adapter the runner obtained can differ from the one requested (#32896).
    pub fn replaced(&self, graphics: &mut solidcraft_ui_egui::GraphicsRecovery, adapter: eframe::wgpu::DeviceType) -> String {
        graphics.replaced = self.losses;
        graphics.software = adapter == eframe::wgpu::DeviceType::Cpu;
        self.message(graphics.software)
    }

    /// What the user is told once a new device draws.
    pub fn message(&self, software: bool) -> String {
        let mut text = if self.out_of_memory {
            solidcraft_ui_egui::tr!("graphics.device_replaced_memory")
        } else {
            solidcraft_ui_egui::tr!("graphics.device_replaced")
        }
        .to_string();
        if software {
            text.push(' ');
            // ("It kept stopping" is said of the driver.)
            text.push_str(if self.software_after_losses() && !self.out_of_memory {
                solidcraft_ui_egui::tr!("graphics.device_replaced_software")
            } else {
                solidcraft_ui_egui::tr!("graphics.device_replaced_fallback")
            });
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
        assert!(recovery.lost(), "keep asking for software after repeated losses");
        assert!(reset.take().is_some_and(|r| r.config.is_some()));
    }

    #[test]
    fn a_software_fallback_is_reported_and_the_next_loss_can_return_to_hardware() {
        use eframe::wgpu::DeviceType;
        let reset = DeviceReset::default();
        let mut recovery =
            Recovery { reset: Some(reset.clone()), software: Some(eframe::egui_wgpu::WgpuConfiguration::default), ..Default::default() };
        let mut graphics = solidcraft_ui_egui::GraphicsRecovery::default();
        assert!(!recovery.lost());
        assert!(reset.take().is_some_and(|r| r.config.is_none()));
        let message = recovery.replaced(&mut graphics, DeviceType::Cpu);
        assert!(graphics.software);
        assert!(message.ends_with(solidcraft_ui_egui::tr!("graphics.device_replaced_fallback")));
        assert!(!recovery.lost());
        assert!(reset.take().is_some_and(|r| r.config.is_none()));
        let message = recovery.replaced(&mut graphics, DeviceType::IntegratedGpu);
        assert!(!graphics.software);
        assert_eq!(message, solidcraft_ui_egui::tr!("graphics.device_replaced"));
        assert!(recovery.lost());
        assert!(reset.take().is_some_and(|r| r.config.is_some()));
        let message = recovery.replaced(&mut graphics, DeviceType::Cpu);
        assert!(graphics.software);
        assert_eq!(graphics.replaced, SOFTWARE_AFTER);
        assert!(message.ends_with(solidcraft_ui_egui::tr!("graphics.device_replaced_software")));
    }

    /// A loss from lack of memory isn't laid on the driver (#42766), nor is the software renderer
    /// that follows several; a driver's loss after it is again.
    #[test]
    fn a_loss_from_lack_of_memory_is_said_as_that() {
        use solidcraft_ui_egui::tr;
        let mut recovery = Recovery { losses: 1, out_of_memory: true, ..Default::default() };
        let memory = tr!("graphics.device_replaced_memory");
        assert_ne!(memory, tr!("graphics.device_replaced"));
        assert_eq!(recovery.message(false), memory);
        recovery.losses = SOFTWARE_AFTER;
        assert_eq!(recovery.message(true), format!("{memory} {}", tr!("graphics.device_replaced_fallback")));
        recovery.out_of_memory = false;
        assert_eq!(recovery.message(false), tr!("graphics.device_replaced"));
    }

    #[test]
    fn a_software_launch_keeps_its_own_configuration() {
        let reset = DeviceReset::default();
        let mut recovery = Recovery { reset: Some(reset.clone()), inputs: Inputs { cpu_renderer: true, ..Default::default() }, ..Default::default() };
        for _ in 0..=SOFTWARE_AFTER {
            assert!(recovery.lost());
            assert!(reset.take().is_some_and(|r| r.config.is_none()));
        }
        assert!(recovery.message(true).ends_with(solidcraft_ui_egui::tr!("graphics.device_replaced_fallback")));
        // pick_cpu_adapter may only find hardware compatible with the window.
        let mut graphics = solidcraft_ui_egui::GraphicsRecovery::default();
        let message = recovery.replaced(&mut graphics, eframe::wgpu::DeviceType::IntegratedGpu);
        assert!(!graphics.software);
        assert_eq!(message, solidcraft_ui_egui::tr!("graphics.device_replaced"));
    }

    #[test]
    fn eframes_runner_cannot_recover() {
        let mut recovery = Recovery::default();
        assert!(!recovery.available());
        recovery.lost();
        assert_eq!(recovery.losses, 1);
    }
}
