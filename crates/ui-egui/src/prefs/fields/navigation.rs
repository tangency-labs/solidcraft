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
            /// Browser-only wheel classification; native platforms keep their scroll phases.
            browser_scroll_wheel: BrowserScrollWheel = BrowserScrollWheel::Automatic, PAGE_NAVIGATION;
            /// The browser's one-time question to make a smooth mouse wheel zoom was answered "don't ask again".
            browser_wheel_hint_dismissed: bool = false, PAGE_NAVIGATION;
        }
    };
}
