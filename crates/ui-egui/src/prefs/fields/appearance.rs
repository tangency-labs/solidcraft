//! Stored preferences on the Appearance page (`PAGE_APPEARANCE`).
//!
//! Each entry is one field of `Prefs`, in `preference_settings!`'s form:
//! `field: Type = default, PAGE[, accept(range)][ => control(...)];`. Add a new preference
//! to the file of the page whose Defaults resets it, in alphabetical order by field name, so
//! two new preferences rarely land on the same line.

macro_rules! appearance_preferences {
    ($next:ident $(, $rest:ident)* ; $($fields:tt)*) => {
        $next! { $($rest),* ; $($fields)*
            /// Retired: a `#rrggbb` here is folded into the accent option of the theme in use, and this is emptied.
            accent: String = String::new(), PAGE_APPEARANCE;
            /// A picture behind the model in place of the view's background; empty for none.
            background_image: String = String::new(), PAGE_APPEARANCE;
            /// Colour vision mode (#778): `off`, `protan`, `deutan` or `tritan`.
            color_vision: solidcraft_theme::ColorVision = solidcraft_theme::ColorVision::Off, PAGE_APPEARANCE;
            /// How wide the edge under the pointer is drawn, in points (#22042): 2, the default, as
            /// before; up to 6 to make it easier to see.
            hover_edge_width: f32 = 2.0, PAGE_APPEARANCE, accept(HOVER_EDGE_WIDTH) => slider("prefs.hover_edge_width", HOVER_EDGE_WIDTH, 0.5, |v| format!("{v:.1} pt"), "prefs:hover_edge_width");
            /// The size of the icons in the ribbon and the Browser (1 = 100 %, the default, to 2), on top
            /// of the interface scale (#38925). Their buttons and rows grow with them, text doesn't.
            icon_scale: f32 = 1.0, PAGE_APPEARANCE, accept(crate::ui_kit::IconScale::RANGE);
            /// The application bar's logo in the theme's accent instead of the theme's logo colours.
            logo_accent: bool = false, PAGE_APPEARANCE;
            /// `dark`, `light` or `system` (follow the operating system), or a theme file's id: a
            /// built-in one (`gruvbox-dark`, …) or one of `custom_themes` (#2255).
            theme: String = "dark".into(), PAGE_APPEARANCE;
            /// Theme used when the operating system is light; unknown ids resolve to Light.
            theme_day: String = "light".into(), PAGE_APPEARANCE;
            /// Desktop: a `solidcraft-theme/1` file another tool writes, followed as the theme and
            /// reloaded when it changes (#7573). Empty (the default): no file is followed.
            theme_follow: String = String::new(), PAGE_APPEARANCE;
            /// Theme used when the operating system is dark; unknown ids resolve to Dark.
            theme_night: String = "dark".into(), PAGE_APPEARANCE;
            /// Per-theme overrides. Raw JSON retains entries from newer or hand-edited settings.
            theme_options: BTreeMap<String, BTreeMap<String, serde_json::Value>> = BTreeMap::new(), PAGE_APPEARANCE;
            /// Interface font: an installed font family (or a font file), or empty for the built-in one
            /// (#1290). Menus, dialogs and labels use it; glyphs it lacks fall back as before.
            ui_font: String = String::new(), PAGE_APPEARANCE;
            /// Interface scale (1 = 100 %), within the kit's range (0.5 to 2.5).
            ui_scale: f32 = 1.0, PAGE_APPEARANCE, accept(crate::ui_kit::prefs_appearance::UI_SCALE);
            /// The 3D view's background, one colour for the whole application (#7688), or `None` (the
            /// default) for the theme's gradient.
            viewport_background: Option<[u8; 3]> = None, PAGE_APPEARANCE;
            /// With `viewport_background` as the top colour, the 3D view's background at the bottom: a
            /// gradient of the user's own (#9230). `None` (the default): `viewport_background` alone, one
            /// colour; without `viewport_background` it does nothing.
            viewport_background_bottom: Option<[u8; 3]> = None, PAGE_APPEARANCE;
            /// A colour halfway down the user's gradient (#9230). `None` (the default): straight from top
            /// to bottom; without `viewport_background_bottom` it does nothing.
            viewport_background_middle: Option<[u8; 3]> = None, PAGE_APPEARANCE;
            /// The 3D view's colours: the theme's own, or the Light or Dark theme's whatever the window
            /// uses (#4146).
            viewport_theme: crate::theme::ViewportTheme = crate::theme::ViewportTheme::Theme, PAGE_APPEARANCE;
            /// The colour of weld beads without one of their own (#24180 W68), or `None` (the
            /// default) for weld blue.
            weld_bead_colour: Option<[u8; 3]> = None, PAGE_APPEARANCE;
            /// Lines across a weld's bead where one section of it ends and the next begins; off, a bead
            /// shows its outline alone.
            weld_section_lines: bool = true, PAGE_APPEARANCE;
        }
    };
}
