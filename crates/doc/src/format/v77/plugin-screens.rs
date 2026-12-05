//! A design saves the face each live-canvas plugin draws on (`plugin_screens`, by plugin id; set
//! with `plugin.screen`), held by the same face target a face's look holds. Absent, no plugin
//! draws on the model, as in designs before this change, so no step is needed. The last release
//! warns about the newer format number, opens the design without its screens, and drops them on
//! its next save.
