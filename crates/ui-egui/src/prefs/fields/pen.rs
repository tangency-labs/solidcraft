//! Stored preferences on the Pen page (`PAGE_PEN`).
//!
//! Each entry is one field of `Prefs`, in `preference_settings!`'s form:
//! `field: Type = default, PAGE[, accept(range)][ => control(...)];`. Add a new preference
//! to the file of the page whose Defaults resets it, in alphabetical order by field name, so
//! two new preferences rarely land on the same line.

macro_rules! pen_preferences {
    ($next:ident $(, $rest:ident)* ; $($fields:tt)*) => {
        $next! { $($rest),* ; $($fields)*
            /// A value field tapped with a finger or a pen, and the sketch dimension box, show the number
            /// pad (#24022). Off: neither does, for a pointer the system takes for a pen (#33837).
            number_pad: bool = true, PAGE_PEN => check_id_help("prefs.number_pad", "prefs.number_pad_tip");
            /// A pen's right-click in the view opens the pen wheel (on) or the menu a mouse gets (off).
            pen_wheel: bool = true, PAGE_PEN;
            /// More on the pen wheel opens the menu's categories as nested rings (on) or the full menu (off).
            pen_wheel_categories: bool = true, PAGE_PEN => check_id_help("prefs.pen.wheel_categories", "prefs.pen.wheel_categories_help");
            /// Clockwise command overrides; all selection slots preserve the original wheel.
            pen_wheel_slots: [Option<String>; crate::pen_wheel::EDITABLE_SLOTS] = Default::default(), PAGE_PEN;
            /// Web app Pencil mode: pen taps toggle items and a pen double-tap takes the whole body or
            /// sketch; short finger taps select on lift, finger drags navigate, and a finger double-tap
            /// on a flat face starts a sketch on it. Off (the default): pens and fingers act as the mouse does.
            pencil_mode: bool = false, PAGE_PEN;
            /// Axis-view twist step; Off keeps rotation free.
            touch_twist_snap: TouchTwistSnap = TouchTwistSnap::Ninety, PAGE_PEN;
            /// Two-finger touchscreen rotation is opt-in.
            touch_twist_turns: bool = false, PAGE_PEN => check_id_help("prefs.touch_twist_turns", "prefs.touch_twist_turns_tip");
            /// Touchscreen drags orbit/pan; off preserves the mouse mapping's selection behavior.
            touchscreen_navigation: bool = false, PAGE_PEN => check_tr("nav.touchscreen.label");
        }
    };
}
