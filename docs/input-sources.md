# Input sources

**Rule: never normalize away where input came from.** A mouse, a pen, a pen's eraser and a finger are different tools. Keep the source and everything the platform reports about each contact, so tools and navigation can treat each one differently, now and on platforms still to come.

## The stream

egui gets its usual events for widgets. Beside them, each platform fills a raw pointer stream and hands it to the app before each frame. The types live in `crates/ui-egui/src/input_sources.rs`:

- `PointerEvent`: `source` (mouse, pen, eraser, touch, unknown), the platform's pointer `id`, `is_primary`, `phase` (down, move, up, cancel, hover enter, hover leave), `buttons` and the `button` that changed, `on_canvas`, and a `Sample`: position in canvas points, timestamp, pressure, tangential pressure, tilt (x/y degrees and altitude/azimuth radians), twist and contact width and height. Each event also carries its coalesced and predicted samples. A reading the platform doesn't have is `None`. The app never fills in a guess.
- `PointerFrame`: one frame's events, the egui touches whose source the platform named (`touch_sources`), whether every contact was lost (window blur, page hidden), and how many events were dropped.
- `Pointers` (`SolveApp::pointers`) follows the contacts from frame to frame: which are down, whether a pen tip is down, and the latest source. Pencil mode's taps (`pencil::PlatformTaps`) are worked out from it.

The input is hostile. An event whose position is not finite is dropped. Every other reading is clamped to its documented range. A frame holds at most `MAX_EVENTS` moves plus `MAX_STATE_EVENTS` downs, ups and cancels, so a contact's start and end survive a flood. If even an end doesn't fit, the frame is marked lost and every contact is let go, so no contact stays reported down. Each event keeps at most `MAX_SAMPLES` coalesced and `MAX_PREDICTED` predicted samples.

## What each platform provides

| | Web (`apps/solidcraft-web/src/pointer_stream.rs`) | Desktop (`apps/solidcraft/src/winit_pointers.rs`) |
|---|---|---|
| Mouse | yes, with buttons | yes, with buttons |
| Touch | yes, with pressure and contact size | yes, with force |
| Pen | tip, eraser, pressure, tangential pressure, tilt, altitude/azimuth, twist, hover | not from winit 0.30 (see below) |
| Coalesced / predicted samples | yes, where the browser has them | no |

The web app reads the canvas's PointerEvents (`pointerdown`, `pointermove`, `pointerup`, `pointercancel`, `pointerover`, `pointerleave`, `getCoalescedEvents`, `getPredictedEvents`) in the window's capture phase, before eframe's listeners run a frame. It also reads Safari's `touchType` to tell which egui touches are an Apple Pencil's. The canvas has `touch-action: none`, so the browser doesn't take pen or finger gestures for scrolling or zooming the page. Button tracking for eframe (`mouse_buttons.rs`) is a separate problem and stays there.

The desktop app gets every main-window event from eframe (`App::repaint_on_window_event`). winit 0.30 has no pen events. On Windows a pen's `WM_POINTER` messages arrive as touches, with the pen's pressure as their force. On macOS and X11 a tablet pen moves the mouse, and Wayland's tablet protocol isn't read. So on the desktop the pen's tilt, twist, barrel buttons, eraser and hover are missing, and on Windows a pen shows up as a touch. Fixing that needs native pen input, without patching winit or egui.

## Behaviour that reads the source

- Pencil mode (web): a pen selects, fingers move the view (`pencil.rs`). Pen presses and lifts, fingers going down and Apple Pencil touches all come from the stream.
- Palm rejection (Pencil mode only): one touch that lands while the pen tip is down is a palm. It doesn't click, it doesn't move the view, and it isn't a finger tap, until it lifts. If a second touch lands while that palm is still down, both become fingers of one gesture, so two fingers still pan and pinch-zoom the view while the pen stays down. A palm that landed on a panel can't take the view this way. With Pencil mode off nothing changes.
- Mouse behaviour is the same as before. egui's events for the mouse are untouched.

## Adding a platform (iOS, Android, a native pen)

1. Read the platform's own events (UITouch with `type`, `force`, `altitudeAngle`, `azimuthAngle(in:)` and `coalescedTouches`/`predictedTouches` on iOS; MotionEvent tool types and axes on Android) and build one `PointerEvent` per event, with positions in egui points.
2. Set `source` from the platform's own device type. Never infer it from position or timing. Use `Unknown` when the platform doesn't say.
3. Leave readings the platform doesn't have as `None`. Don't pass a platform's default value off as a reading.
4. Push each event into a `PointerFrame` (it sanitizes and caps). If the platform also turns contacts into egui touches, name their sources with `note_touch_source`. Set `lost` when contacts end without being heard.
5. Hand the frame over before each frame: `SolveApp::raw_input_hook_with_input` (with Pencil mode's filtering) or `raw_input_hook_with_pointers` (without it).
6. Add conversion tests with synthetic platform events next to the platform's reader, as `pointer_stream.rs` and `winit_pointers.rs` do.
