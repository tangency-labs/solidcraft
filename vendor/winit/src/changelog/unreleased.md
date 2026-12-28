The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/).

The sections should follow the order `Added`, `Changed`, `Deprecated`,
`Removed`, and `Fixed`.

Platform specific changed should be added to the end of the section and grouped
by platform name. Common API additions should have `, implemented` at the end
for platforms where the API was initially implemented. See the following example
on how to add them:

```md
### Added

- Add `Window::turbo()`, implemented on X11, Wayland, and Web.
- On X11, add `Window::some_rare_api`.
- On X11, add `Window::even_more_rare_api`.
- On Wayland, add `Window::common_api`.
- On Windows, add `Window::some_rare_api`.
```

When the change requires non-trivial amount of work for users to comply
with it, the migration guide should be added below the entry, like:

```md
- Deprecate `Window` creation outside of `EventLoop::run`

  This was done to simply migration in the future. Consider the
  following code:

  // Code snippet.

  To migrate it we should do X, Y, and then Z, for example:

  // Code snippet.

```

The migration guide could reference other migration examples in the current
changelog entry.

## Unreleased

### Added

- On Wayland, implement `WindowEvent::PinchGesture` and `WindowEvent::RotationGesture`,
  delivered through the `zwp_pointer_gestures_v1` protocol when the compositor implements it.
  SolidCraft: backport of the gesture part of rust-windowing/winit#4338 (winit 0.31 only
  upstream), so a trackpad pinch reaches the application on Linux.
- On Windows, add `platform::windows::set_touchpad_wheels`, off by default: on, a touchpad's
  two-finger scroll is reported as `MouseScrollDelta::PixelDelta` instead of lines.
  SolidCraft: Windows sends it as mouse wheel messages, so the app had no pixels to pan with
  (#15353).

### Fixed

- On Windows 11, a window that isn't maximized or fullscreen takes the rect `WM_DPICHANGED`
  suggests. SolidCraft: same behaviour as rust-windowing/winit#4341 (winit 0.31 only upstream),
  so a window moved to a monitor with another scale doesn't stay on the boundary.
- On X11, `Window::set_ime_allowed` keeps the window's input context, and it and
  `Window::set_ime_cursor_area` wait until the input method has given its keys back.
  SolidCraft: keys were lost, input methods switched themselves off, and the window could hang
  (#37115).
