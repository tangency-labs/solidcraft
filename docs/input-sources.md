# Input sources

**Rule: never normalize away where input came from.** A mouse, a pen, a pen's eraser and a finger are different tools. Keep the source and everything the platform reports about each contact, so tools and navigation can treat each one differently, now and on platforms still to come.

## The stream

egui gets its usual events for widgets. Beside them, each platform fills a raw pointer stream and hands it to the app before each frame. The types live in `crates/ui-egui/src/input_sources.rs`:

- `PointerEvent`: `source` (mouse, pen, eraser, touch, unknown), the platform's pointer `id`, `is_primary`, `phase` (down, move, up, cancel, hover enter, hover leave), `buttons` and the `button` that changed, `on_canvas`, and a `Sample`: position in canvas points, timestamp, pressure, tangential pressure, tilt (x/y degrees and altitude/azimuth radians), twist and contact width and height. Each event also carries its coalesced and predicted samples. A reading the platform doesn't have is `None`. The app never fills in a guess.
- `PointerFrame`: one frame's events, the egui touches whose source the platform named (`touch_sources`), whether every contact was lost (window blur, page hidden), and how many events were dropped.
- `Pointers` (`SolveApp::pointers`) follows the contacts from frame to frame: which are down, whether a pen tip is down, and the latest source. Pencil mode's taps (`pencil::PlatformTaps`) are worked out from it.

The input is hostile. An event whose position is not finite is dropped. Every other reading is clamped to its documented range. A frame holds at most `MAX_EVENTS` moves plus `MAX_STATE_EVENTS` downs, ups and cancels, so a contact's start and end survive a flood. If even an end doesn't fit, the frame is marked lost and every contact is let go, so no contact stays reported down. Each event keeps at most `MAX_SAMPLES` coalesced and `MAX_PREDICTED` predicted samples.

## What each platform provides

| | Web (`apps/solidcraft-web/src/pointer_stream.rs`) | Desktop (`apps/solidcraft/src/winit_pointers.rs`) | Native iPad (same winit adapter) |
|---|---|---|---|
| Mouse | yes, with buttons | yes, with buttons | yes, where winit reports them |
| Touch | yes, with pressure and contact size | yes, with force | yes, separate from Pencil |
| Pen | tip, eraser, pressure, tangential pressure, tilt, altitude/azimuth, twist, hover | not from winit 0.30 (see below) | Pencil tip, pressure and altitude |
| Coalesced / predicted samples | yes, where the browser has them | no | no |

The web app reads the canvas's PointerEvents (`pointerdown`, `pointermove`, `pointerup`, `pointercancel`, `pointerover`, `pointerleave`, `getCoalescedEvents`, `getPredictedEvents`) in the window's capture phase, before eframe's listeners run a frame. It also reads Safari's `touchType` to tell which egui touches are an Apple Pencil's. The canvas has `touch-action: none`, so the browser doesn't take pen or finger gestures for scrolling or zooming the page. Button tracking for eframe (`mouse_buttons.rs`) is a separate problem and stays there.

The desktop app gets every main-window event from eframe (`App::repaint_on_window_event`). winit 0.30 has no pen events. On Windows a pen's `WM_POINTER` messages arrive as touches, with the pen's pressure as their force. On macOS and X11 a tablet pen moves the mouse, and Wayland's tablet protocol isn't read. So on the desktop the pen's tilt, twist, barrel buttons, eraser and hover are missing, and on Windows a pen shows up as a touch. Fixing that needs native pen input, without patching winit or egui.

The native iPad host reuses the winit adapter. On iOS, winit sets `Force::Calibrated::altitude_angle` only for `UITouchType::Pencil`; the adapter uses that explicit platform distinction to report `Source::Pen`. It remembers the source until release or cancellation, even when a later event has no force data, and names the matching egui touch so Pencil mode excludes it from finger navigation. A pressure-sensitive finger stays a finger. This distinction is enabled only on iOS; desktop input retains its existing classification. Azimuth, hover, double-tap, squeeze and coalesced/predicted samples are not exposed by this initial native adapter.

Native frames also set `native_touch_pointer`: egui-winit normally gives its mouse mirror to the first touch, which may be a resting finger. While a Pencil is down, the shared raw-input hook derives the widget pointer from that typed Pencil stream and keeps finger touches for navigation. A finger cannot take its pointer position or release it. Pencil cancellation and primary finger cancellation discard the held widget press without manufacturing a click; cancelling a palm cannot release an active Pencil. Focus loss and background occlusion discard all contacts, pending taps and navigation ownership.

## Behaviour that reads the source

- Pencil mode (web and native iPad): a pen selects and draws, finger drags move the view (`pencil.rs`). In tablet layout, a short single-finger tap also selects through the common picker: model edges have a 14-point reach, compared with the mouse's ordinary 6 points. Tapping another edge adds it; tapping a selected edge removes it. Movement beyond the camera's 6-point drag threshold, multiple fingers, cancellation and Pencil strokes cannot become selection taps.
- Palm rejection (Pencil mode only): one touch resting on the screen when the pen tip is down is a palm, including a finger that arrived before the Pencil. It doesn't click, move the view or become a tap until it lifts. If a second touch lands while that palm is still down, both become fingers of one gesture, so two fingers still pan and pinch-zoom while the pen stays down. A palm that landed on a panel can't take the view this way. Tablet Finger mode lets fingers use drawing tools again even after a Pencil has been used.
- Mouse behaviour is the same as before. egui's events for the mouse are untouched.

## Adding a platform (iOS, Android, a native pen)

1. Read the platform's own events (UITouch with `type`, `force`, `altitudeAngle`, `azimuthAngle(in:)` and `coalescedTouches`/`predictedTouches` on iOS; MotionEvent tool types and axes on Android) and build one `PointerEvent` per event, with positions in egui points.
2. Set `source` from the platform's own device type. Never infer it from position or timing. Use `Unknown` when the platform doesn't say.
3. Leave readings the platform doesn't have as `None`. Don't pass a platform's default value off as a reading.
4. Push each event into a `PointerFrame` (it sanitizes and caps). If the platform also turns contacts into egui touches, name their sources with `note_touch_source`. Set `lost` when contacts end without being heard.
5. Hand the frame over before each frame: `SolveApp::raw_input_hook_with_input` (with Pencil mode's filtering) or `raw_input_hook_with_pointers` (without it).
6. Add conversion tests with synthetic platform events next to the platform's reader, as `pointer_stream.rs` and `winit_pointers.rs` do.
