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
//!
//! In VR the lost device was the VR runtime's, so it can't be made again as it was: VR names what
//! the new one is made with ([`Instead`], `Vr::device_lost`).

use eframe::egui_wgpu::WgpuConfiguration;
use solidcraft_window_gpu::recovery::{AfterLoss, DeviceReset, after_loss};

/// A new device made otherwise than the lost one was, for a window whose lost device was not its
/// own to make again: VR made it (`Vr::device_lost`).
pub struct Instead {
    /// What to make first: a new VR session's device, or the window's own setup.
    pub first: WgpuConfiguration,
    /// What to make when `first` gives the window no device; `None`: the software renderer, as
    /// after any loss.
    pub then: Option<WgpuConfiguration>,
}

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
    /// losses. `instead` is told whether it is the software renderer's and may name another setup
    /// than the lost device's to make it with (a software one is made all the same). Returns
    /// whether the new one is the software renderer's.
    pub fn lost(&mut self, instead: impl FnOnce(bool) -> Option<Instead>) -> bool {
        self.losses = self.losses.saturating_add(1);
        let software = after_loss(self.losses, self.on_software) == AfterLoss::Software;
        if software {
            self.on_software = true;
        }
        self.switched = software;
        // Told even with no runner to ask: what lived on the lost device goes either way.
        let instead = instead(software);
        if let Some(reset) = &self.reset {
            let fallback = self.software.map(|make| make());
            let (config, fallback) = match instead {
                Some(Instead { first, then }) if !software => (Some(first), then.or(fallback)),
                _ => (if software { fallback.clone() } else { None }, fallback),
            };
            reset.request(config, fallback);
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
            assert!(!recovery.lost(|_| None), "loss {loss}");
            let request = reset.take();
            assert!(
                request.as_ref().is_some_and(|r| r.config.is_none() && r.fallback.is_some()),
                "loss {loss}: the same device setup, software as fallback"
            );
        }
        assert!(recovery.lost(|_| None), "the third loss");
        assert!(reset.take().is_some_and(|r| r.config.is_some()));
        assert!(recovery.message(true).len() > recovery.message(false).len());
        assert!(!recovery.lost(|_| None), "already on software: made again there");
        assert!(reset.take().is_some_and(|r| r.config.is_none()));
    }

    /// A setup with `mode` for its present mode, to tell the setups of a request apart.
    fn setup(mode: eframe::wgpu::PresentMode) -> WgpuConfiguration {
        let mut config = WgpuConfiguration::default();
        config.surface.present_mode = mode;
        config
    }

    /// The present mode of a request's setup, `None` for "as the lost device was made".
    fn mode(config: Option<&WgpuConfiguration>) -> Option<eframe::wgpu::PresentMode> {
        config.map(|c| c.surface.present_mode)
    }

    /// A setup named instead of the lost device's is made first, with its own fallback or else the
    /// software renderer's; once the losses switch to the software renderer, that is made all the
    /// same, and `instead` is told so (VR then lets go of its session).
    #[test]
    fn a_setup_named_instead_is_made_first_until_software_takes_over() {
        use eframe::wgpu::PresentMode::{AutoNoVsync, Fifo, Mailbox};
        let reset = DeviceReset::default();
        let mut recovery = Recovery { reset: Some(reset.clone()), software: Some(|| setup(Fifo)), ..Default::default() };
        let told = std::cell::Cell::new(None);
        assert!(!recovery.lost(|software| {
            told.set(Some(software));
            Some(Instead { first: setup(AutoNoVsync), then: Some(setup(Mailbox)) })
        }));
        assert_eq!(told.get(), Some(false));
        let request = reset.take().expect("a request");
        assert_eq!((mode(request.config.as_ref()), mode(request.fallback.as_ref())), (Some(AutoNoVsync), Some(Mailbox)));
        // VR couldn't open again: the window's own setup, then the software renderer.
        recovery.lost(|_| Some(Instead { first: setup(Mailbox), then: None }));
        let request = reset.take().expect("a request");
        assert_eq!((mode(request.config.as_ref()), mode(request.fallback.as_ref())), (Some(Mailbox), Some(Fifo)));
        // The losses before the one that switches to the software renderer.
        while recovery.losses + 1 < SOFTWARE_AFTER {
            recovery.lost(|_| None);
            reset.take();
        }
        assert!(recovery.lost(|software| {
            told.set(Some(software));
            Some(Instead { first: setup(AutoNoVsync), then: None })
        }));
        assert_eq!(told.get(), Some(true), "told that the software renderer is next");
        let request = reset.take().expect("a request");
        assert_eq!((mode(request.config.as_ref()), mode(request.fallback.as_ref())), (Some(Fifo), Some(Fifo)), "software, not VR's device");
    }

    #[test]
    fn eframes_runner_cannot_recover() {
        let mut recovery = Recovery::default();
        assert!(!recovery.available());
        let told = std::cell::Cell::new(false);
        recovery.lost(|_| {
            told.set(true);
            None
        });
        assert_eq!(recovery.losses, 1);
        assert!(told.get(), "what lived on the lost device is told even with no runner to ask");
    }
}
