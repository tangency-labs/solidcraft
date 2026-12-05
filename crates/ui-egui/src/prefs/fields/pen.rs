//! Stored preferences on the Pen page (`PAGE_PEN`).
//!
//! Each entry is one field of `Prefs`, in `preference_settings!`'s form:
//! `field: Type = default, PAGE[, accept(range)][ => control(...)];`. Add a new preference
//! to the file of the page whose Defaults resets it, in alphabetical order by field name, so
//! two new preferences rarely land on the same line.

macro_rules! pen_preferences {
    ($next:ident $(, $rest:ident)* ; $($fields:tt)*) => {
        $next! { $($rest),* ; $($fields)*
            /// Web app Pencil mode: pen taps select items or open the selected item's menu; a pen
            /// double-tap selects the whole body or sketch. Short finger taps select on lift; finger
            /// drags navigate, and a finger double-tap starts a sketch on a flat face or zooms to a
            /// curved face. Off (the default): use the usual drawing and navigation gestures. The
            /// pen/touch tap menu is available in either mode.
            pencil_mode: bool = false, PAGE_PEN;
            /// Touchscreen drags orbit/pan; off preserves the mouse mapping's selection behavior.
            touchscreen_navigation: bool = false, PAGE_PEN => check_tr("nav.touchscreen.label");
        }
    };
}
