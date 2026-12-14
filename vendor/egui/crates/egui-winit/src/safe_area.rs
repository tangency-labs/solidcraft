#[cfg(target_os = "ios")]
pub use ios::get_safe_area_insets;

/// A docked keyboard consumes the bottom of the window, not the drawable surface.
#[cfg(any(test, target_os = "ios"))]
fn keyboard_bottom_inset(bounds: egui::Rect, keyboard: egui::Rect, safe_bottom: f32) -> f32 {
    let safe_bottom = if safe_bottom.is_finite() {
        safe_bottom.max(0.0)
    } else {
        0.0
    };
    if !bounds.is_finite() || !bounds.size().is_finite() || !bounds.is_positive() {
        return safe_bottom;
    }
    let safe_bottom = safe_bottom.min(bounds.height());
    if !keyboard.is_finite() || !keyboard.is_positive() {
        return safe_bottom;
    }
    let covered = keyboard.intersect(bounds);
    // Floating or off-window keyboards must not shrink the entire workspace.
    if !covered.is_positive()
        || covered.width() < bounds.width() - 1.0
        || covered.bottom() < bounds.bottom() - 1.0
    {
        return safe_bottom;
    }
    safe_bottom.max(bounds.bottom() - covered.top())
}

#[cfg(target_os = "ios")]
mod ios {
    use egui::{SafeAreaInsets, epaint::MarginF32, pos2, vec2};
    use objc2_foundation::MainThreadMarker;
    use objc2_ui_kit::UIView;
    use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    use winit::window::Window;

    /// Gets the iOS safe area insets, including the docked software keyboard.
    ///
    /// A safe area defines the area within a view that isn’t covered by a navigation bar, tab bar,
    /// toolbar, or other views a window might provide. Safe areas are essential for avoiding a
    /// device’s interactive and display features, like Dynamic Island on iPhone or the camera
    /// housing on some Mac models.
    ///
    /// Once winit v0.31 has been released this can be removed in favor of
    /// `winit::Window::safe_area`.
    pub fn get_safe_area_insets(window: &Window) -> SafeAreaInsets {
        let Some(_main_thread_marker) = MainThreadMarker::new() else {
            log::error!("Getting safe area insets needs to be performed on the main thread");
            return SafeAreaInsets::default();
        };
        let Ok(handle) = window.window_handle() else {
            return SafeAreaInsets::default();
        };
        let RawWindowHandle::UiKit(handle) = handle.as_raw() else {
            return SafeAreaInsets::default();
        };

        #[expect(unsafe_code)]
        unsafe {
            // SAFETY: winit's borrowed UIKit handle identifies a live UIView owned by this
            // Window. The window stays borrowed for this call, and UIKit is used only on the
            // main thread. Multiple scenes can each have a key window, so never select one
            // from UIApplication: these insets belong to the exact drawable view supplied.
            let view = handle.ui_view.cast::<UIView>().as_ref();
            let insets = view.safeAreaInsets();
            // The guide follows docked keyboards by default. Both rectangles are already in
            // this view's coordinates, including in Split View and Stage Manager.
            let keyboard = view.keyboardLayoutGuide().layoutFrame();
            let bounds = view.bounds();
            let bounds = egui::Rect::from_min_size(
                pos2(bounds.origin.x as f32, bounds.origin.y as f32),
                vec2(bounds.size.width as f32, bounds.size.height as f32),
            );
            let keyboard = egui::Rect::from_min_size(
                pos2(keyboard.origin.x as f32, keyboard.origin.y as f32),
                vec2(keyboard.size.width as f32, keyboard.size.height as f32),
            );
            SafeAreaInsets(MarginF32 {
                top: insets.top as f32,
                left: insets.left as f32,
                right: insets.right as f32,
                bottom: super::keyboard_bottom_inset(bounds, keyboard, insets.bottom as f32),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::keyboard_bottom_inset;
    use egui::{Rect, pos2, vec2};

    #[test]
    fn docked_keyboard_insets_use_window_coordinates_and_restore_the_safe_area() {
        // A nonzero origin also exercises a window displaced from the screen's origin.
        let window = Rect::from_min_size(pos2(40.0, 60.0), vec2(800.0, 600.0));
        let keyboard = Rect::from_min_size(pos2(40.0, 400.0), vec2(800.0, 300.0));
        assert_eq!(keyboard_bottom_inset(window, keyboard, 20.0), 260.0);
        let hidden = Rect::from_min_size(pos2(40.0, 640.0), vec2(800.0, 20.0));
        assert_eq!(keyboard_bottom_inset(window, hidden, 20.0), 20.0);
        assert_eq!(keyboard_bottom_inset(window, Rect::NOTHING, 20.0), 20.0);
        let floating = Rect::from_min_size(pos2(120.0, 460.0), vec2(300.0, 200.0));
        assert_eq!(keyboard_bottom_inset(window, floating, 20.0), 20.0);
        let outside = keyboard.translate(vec2(0.0, 500.0));
        assert_eq!(keyboard_bottom_inset(window, outside, 20.0), 20.0);
    }

    #[test]
    fn docked_keyboard_insets_reject_invalid_geometry_and_stay_inside_the_window() {
        let window = Rect::from_min_size(pos2(0.0, 0.0), vec2(320.0, 240.0));
        let oversized = Rect::from_min_size(pos2(-100.0, -100.0), vec2(1000.0, 1000.0));
        assert_eq!(keyboard_bottom_inset(window, oversized, 20.0), 240.0);
        for coordinate in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let invalid = Rect::from_min_size(pos2(coordinate, 0.0), vec2(320.0, 200.0));
            assert_eq!(keyboard_bottom_inset(window, invalid, 20.0), 20.0);
        }
        assert_eq!(keyboard_bottom_inset(window, Rect::ZERO, -20.0), 0.0);
        assert_eq!(keyboard_bottom_inset(window, Rect::ZERO, f32::NAN), 0.0);
        assert_eq!(keyboard_bottom_inset(window, Rect::ZERO, 300.0), 240.0);
        let overflow = Rect::from_min_max(pos2(-f32::MAX, -f32::MAX), pos2(f32::MAX, f32::MAX));
        assert_eq!(keyboard_bottom_inset(overflow, oversized, 20.0), 20.0);
    }

    #[test]
    fn docked_keyboard_insets_follow_each_split_view_own_bounds_and_guide() {
        let narrow = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 700.0));
        let wide = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
        let narrow_docked = Rect::from_min_size(pos2(0.0, 450.0), vec2(400.0, 250.0));
        let wide_hidden = Rect::from_min_size(pos2(0.0, 580.0), vec2(800.0, 20.0));
        assert_eq!(keyboard_bottom_inset(narrow, narrow_docked, 20.0), 250.0);
        assert_eq!(keyboard_bottom_inset(wide, wide_hidden, 20.0), 20.0);

        // Moving focus to the other view changes only that view's own keyboard guide.
        let narrow_hidden = Rect::from_min_size(pos2(0.0, 680.0), vec2(400.0, 20.0));
        let wide_docked = Rect::from_min_size(pos2(0.0, 300.0), vec2(800.0, 300.0));
        assert_eq!(keyboard_bottom_inset(narrow, narrow_hidden, 20.0), 20.0);
        assert_eq!(keyboard_bottom_inset(wide, wide_docked, 20.0), 300.0);
    }
}
