Original Joinery sample plugin. Mortise, Tenon and Dovetail each create a rectangular
blank using solid.box, not a finished joint. The native UI test harness packages this
manifest with the existing original `src/plugin_menu_fixture.wat` component, substituting
PLUGIN_PACKAGE and PLUGIN_VERSION from the current API. No new compiled binary is stored.
`install_joinery` in `src/plugin_menu_tests.rs` installs that ZIP through plugin.install.
For before screenshots, package a second copy without runtime.ribbon_tab and tools@0.1.
