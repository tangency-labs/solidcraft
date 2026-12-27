//! AppKit never sees a double-click on the app's own title bar, so the app applies the setting.

use objc2_foundation::{NSString, NSUserDefaults};
use solidcraft_ui_egui::window_chrome::WindowAction;

pub fn double_click_action() -> Option<WindowAction> {
    let setting = NSUserDefaults::standardUserDefaults().stringForKey(&NSString::from_str("AppleActionOnDoubleClick"));
    action_for(setting.map(|s| s.to_string()).as_deref())
}

fn action_for(setting: Option<&str>) -> Option<WindowAction> {
    match setting {
        Some("Minimize") => Some(WindowAction::Minimize),
        Some("None") => None,
        // Fill has no window command of its own.
        _ => Some(WindowAction::Toggle),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_system_setting_maps_to_its_window_action() {
        assert_eq!(action_for(Some("Minimize")), Some(WindowAction::Minimize));
        assert_eq!(action_for(Some("None")), None);
        for zoom in [Some("Maximize"), Some("Fill"), None, Some("something new")] {
            assert_eq!(action_for(zoom), Some(WindowAction::Toggle), "{zoom:?}");
        }
    }
}
