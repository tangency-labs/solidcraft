//! Stored preferences on the Navigation page (`PAGE_NAVIGATION`) that stay SolidCraft's own: the
//! page's shared settings are the kit's `NavigationSettings` (`Prefs::navigation`), stored at the
//! top level beside these.
//!
//! Each entry is one field of `Prefs`, in `preference_settings!`'s form:
//! `field: Type = default, PAGE[, accept(range)][ => control(...)];`. Add a new preference
//! to the file of the page whose Defaults resets it, in alphabetical order by field name, so
//! two new preferences rarely land on the same line.

macro_rules! navigation_preferences {
    ($next:ident $(, $rest:ident)* ; $($fields:tt)*) => {
        $next! { $($rest),* ; $($fields)*
            /// X, Y or Z pressed during a mouse orbit drag turns the model about that axis alone while
            /// the key is held (#5398). Off by default.
            axis_orbit_keys: bool = false, PAGE_NAVIGATION;
            /// Browser-only wheel classification; native platforms keep their scroll phases.
            browser_scroll_wheel: BrowserScrollWheel = BrowserScrollWheel::Automatic, PAGE_NAVIGATION;
            /// The browser's one-time question to make a smooth mouse wheel zoom was answered "don't ask again".
            browser_wheel_hint_dismissed: bool = false, PAGE_NAVIGATION;
            /// A key that, held during a free orbit drag or two-finger orbit, keeps the horizon level
            /// while it is held: sideways motion turns about the world's up axis and the view does not
            /// roll; up and down still go on over the top (#29141). `none` (default), `alt`, `ctrl` or a
            /// key's name. A key the mouse mapping, a shortcut, `free_orbit_key` or
            /// `roll_key` has is refused when chosen; one taken later does nothing.
            level_key: String = "none".into(), PAGE_NAVIGATION;
            /// Which corner of the 3D viewport shows the view navigator (#28233). Top right by default.
            navigator_position: NavigatorPosition = NavigatorPosition::default(), PAGE_NAVIGATION;
            /// How large the view navigator is drawn, set in its right-click menu (#38988).
            navigator_size: NavigatorSize = NavigatorSize::default(), PAGE_NAVIGATION;
            /// Independent tool orders for the model and sketch context rings.
            radial_tools: crate::radial_context::Config = Default::default(), PAGE_NAVIGATION;
        }
    };
}
