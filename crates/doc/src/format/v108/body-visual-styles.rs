//! A design saves visual style overrides by body name in `body_visual_styles`. Bodies without
//! an override follow the 3D view's visual style, as every body in an older design does. The
//! last release warns about the newer format, opens the design using the view's style, and
//! preserves the overrides it cannot read when saving. An older version cannot update the
//! saved names. Rename, remove or replace styled bodies only in a version with body styles.
