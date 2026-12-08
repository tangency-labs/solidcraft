//! Stable preset identities shared by image and animation export.

pub(crate) const QUICK_ENVIRONMENTS: &[(&str, &str, &str)] = &[
    ("studio", "animation.workspace.quick_environment_studio", "NATIVE-STUDIO-001"),
    ("workbench", "animation.workspace.quick_environment_workbench", "NATIVE-STUDIO-006"),
    ("dark", "animation.workspace.quick_environment_dark", "NATIVE-STUDIO-005"),
    ("overcast", "animation.workspace.quick_environment_overcast", "NATIVE-STUDIO-017"),
];

pub(crate) const SIZE_PRESETS: [(&str, &str, Option<(u32, u32)>); 6] = [
    ("720", "render.size_preview", Some((1280, 720))),
    ("1080", "render.size_full_hd", Some((1920, 1080))),
    ("4k", "render.size_4k", Some((3840, 2160))),
    ("8k", "render.size_8k_uhd", Some((7680, 4320))),
    ("square", "render.size_square", Some((2048, 2048))),
    ("custom", "render.size_custom", None),
];

pub(crate) const QUALITY_IDS: [&str; 3] = ["Q-001", "Q-002", "Q-003"];

pub(crate) const QUICK_QUALITIES: [(&str, &str); 3] = [
    ("quick", "animation.workspace.quick_quality_quick"),
    ("standard", "animation.workspace.quick_quality_standard"),
    ("final", "animation.workspace.quick_quality_final"),
];
