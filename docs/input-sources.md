# Input sources

**Rule: never normalize away where input came from.** A mouse, a pen, a pen's eraser and a finger are different tools. Keep the source and everything the platform reports about each contact, so tools and navigation can treat each one differently, now and on platforms still to come.

## The stream

egui gets its usual events for widgets. Beside them, each platform fills a raw pointer stream and hands it to the app before each frame. The types live in `crates/ui-egui/src/input_sources.rs`:

- `PointerEvent`: `source` (mouse, pen, eraser, touch, unknown), the platform's pointer `id`, `is_primary`, `phase` (down, move, up, cancel, hover enter, hover leave), `buttons` and the `button` that changed, `on_canvas`, and a `Sample`: position in canvas points, timestamp, pressure, tangential pressure, tilt (x/y degrees and altitude/azimuth radians), twist and contact width and height. Each event also carries its coalesced and predicted samples. A reading the platform doesn't have is `None`. The app never fills in a guess.
- `PointerFrame`: one frame's events, the egui touches whose source the platform named (`touch_sources`), whether every contact was lost (window blur, page hidden), and how many events were dropped.
- `Pointers` (`SolveApp::pointers`) follows the contacts from frame to frame: which are down, whether a pen tip is down, and the latest source. Pen and finger taps (`pencil::PlatformTaps`) are worked out from it.

The input is hostile. An event whose position is not finite is dropped. Every other reading is clamped to its documented range. A frame holds at most `MAX_EVENTS` moves plus `MAX_STATE_EVENTS` downs, ups and cancels, so a contact's start and end survive a flood. If even an end doesn't fit, the frame is marked lost and every contact is let go, so no contact stays reported down. Each event keeps at most `MAX_SAMPLES` coalesced and `MAX_PREDICTED` predicted samples.

## What each platform provides

| | Web (`apps/solidcraft-web/src/pointer_stream.rs`) | Desktop (`apps/solidcraft/src/winit_pointers.rs`) | Native iPad (same winit adapter) |
|---|---|---|---|
| Mouse | yes, with buttons | yes, with buttons | yes, where winit reports them |
| Touch | yes, with pressure and contact size | yes, with force | yes, separate from Pencil |
| Pen | tip, eraser, pressure, tangential pressure, tilt, altitude/azimuth, twist, hover | X11: tip, eraser device, pressure, tilt and buttons through XInput2; elsewhere not from winit 0.30 (see below) | Pencil tip, pressure, altitude, hover, double-tap and squeeze |
| Coalesced / predicted samples | yes, where the browser has them | coalesced: a frame's moves of one pointer are joined into one move, as a browser does; predicted: no | moves joined within a frame, no prediction |

The web app reads the canvas's PointerEvents (`pointerdown`, `pointermove`, `pointerup`, `pointercancel`, `pointerover`, `pointerleave`, `getCoalescedEvents`, `getPredictedEvents`) in the window's capture phase, before eframe's listeners run a frame. It also reads Safari's `touchType` to tell which egui touches are an Apple Pencil's. The canvas has `touch-action: none`, so the browser doesn't take pen or finger gestures for scrolling or zooming the page. Button tracking for eframe (`mouse_buttons.rs`) is a separate problem and stays there.

The desktop app gets every main-window event from eframe (`App::repaint_on_window_event`). winit 0.30 has no pen events. On Windows a pen's `WM_POINTER` messages arrive as touches, with the pen's pressure as their force. On macOS a tablet pen moves the mouse, and Wayland's tablet protocol isn't read. So there the pen's tilt, twist, barrel buttons, eraser and hover are missing, and on Windows a pen shows up as a touch. Fixing that needs native pen input, without patching winit or egui.

On X11 (and XWayland, the default on KDE and GNOME) the mouse and pen come from `apps/solidcraft/src/x11_pointers.rs`. It opens its own X connection and selects motion and button events on the main window for every slave pointer device, because winit only sees the master pointer, where a pen and a mouse are one device. Each event keeps its device: a pen or eraser when XInput's device type says `TABLET`, `STYLUS` or `ERASER`, or the device has an absolute `Abs Pressure` axis and X doesn't call it a touchpad (`TOUCHPAD`, or `TOUCH` for a tablet's finger surface), and the mouse otherwise. Pressure is the pressure axis over its range, tilt is the tilt axes in degrees. Touchscreens stay with winit's touch events, and egui still gets its pointer from winit, so egui sees the pen as the mouse, like the web app's egui does. If the X server refuses any of it, the stream takes winit's mouse events as before.

The native iPad host reuses the winit adapter. On iOS, winit sets `Force::Calibrated::altitude_angle` only for `UITouchType::Pencil`; the adapter uses that explicit platform distinction to report `Source::Pen`. It remembers the source until release or cancellation, even when a later event has no force data, and names the matching egui touch so Pencil mode excludes it from finger navigation. A pressure-sensitive finger stays a finger. This distinction is enabled only on iOS; desktop input retains its existing classification. The native bridge also forwards hover position and available hover angles, plus the system-preferred double-tap and squeeze actions. The adapter joins moves delivered within a frame. UIKit’s additional coalesced and predicted touch samples are unavailable. Physical Pencil behavior still needs hardware verification; Simulator tests cannot certify it.

Native frames also set `native_touch_pointer`: egui-winit normally gives its mouse mirror to the first touch, which may be a resting finger. While a Pencil is down, the shared raw-input hook derives the widget pointer from that typed Pencil stream and keeps finger touches for navigation. A finger cannot take its pointer position or release it. Pencil cancellation and primary finger cancellation discard the held widget press without manufacturing a click; cancelling a palm cannot release an active Pencil. Focus loss and background occlusion discard all contacts, pending taps and navigation ownership.

## Behaviour that reads the source

- Pen selection uses the reported source, with Pencil mode on or off: taps toggle picks, empty taps clear, and double-taps select the whole body or sketch (`pencil.rs`, `viewport.rs`). Pencil mode controls finger navigation and double-taps. Pen presses and lifts, fingers going down and mirrored pen touches all come from the stream.
- Pencil mode (web and native iPad): a pen selects and draws, finger drags move the view (`pencil.rs`). In tablet layout, a short single-finger tap also selects through the common picker: model edges have a 14-point reach, compared with the mouse's ordinary 6 points. Tapping another edge adds it; tapping a selected edge removes it. Movement beyond the camera's 6-point drag threshold, multiple fingers, cancellation and Pencil strokes cannot become selection taps.
- Palm rejection (Pencil mode only): one touch resting on the screen when the pen tip is down is a palm, including a finger that arrived before the Pencil. It doesn't click, move the view or become a tap until it lifts. If a second touch lands while that palm is still down, both become fingers of one gesture, so two fingers still pan and pinch-zoom while the pen stays down. A palm that landed on a panel can't take the view this way. Tablet Finger mode lets fingers use drawing tools again even after a Pencil has been used.
- Sketch entry (`pencil::sketch_stroke`): with no tool or sketch open, a bare pen tip can start drawing on a picked planar face or visible plane. The pen starts drawing when egui recognizes a drag. Short taps still select. The first stroke becomes a line, and the view turns to face the sketch after lift. A stroke that starts in empty space still box-selects, even if it crosses a face later. This works without Pencil mode.
- Mouse behaviour is the same as before. egui's events for the mouse are untouched.

## Adding a platform (iOS, Android, a native pen)

1. Read the platform's own events (UITouch with `type`, `force`, `altitudeAngle`, `azimuthAngle(in:)` and `coalescedTouches`/`predictedTouches` on iOS; MotionEvent tool types and axes on Android) and build one `PointerEvent` per event, with positions in egui points.
2. Set `source` from the platform's own device type. Never infer it from position or timing. Use `Unknown` when the platform doesn't say.
3. Leave readings the platform doesn't have as `None`. Don't pass a platform's default value off as a reading.
4. Push each event into a `PointerFrame` (it sanitizes and caps). If the platform also turns contacts into egui touches, name their sources with `note_touch_source`. Set `lost` when contacts end without being heard.
5. Hand the frame over before each frame: `SolveApp::raw_input_hook_with_input`. The web and desktop apps both use it, so Pencil mode, pen button jobs and the pen tip's click distance behave the same everywhere.
6. Add conversion tests with synthetic platform events next to the platform's reader, as `pointer_stream.rs` and `winit_pointers.rs` do.

## Discovering pen buttons

Pointer Events describe each event's held buttons, not the buttons a pen could have. A hover
press with `buttons=2` or `4` and pressure zero is still evidence of a barrel button. The raw pen
listener requests a frame itself: eframe listens to compatibility mouse movement and recognised
mouse buttons, so a pen-only hover event must not wait for the next tip tap to drain the queue. Eraser bits
alone do not prove contact: an eraser with zero pressure can hover too. Some platforms report an
eraser button only when the tip touches, so there is no earlier pointer event to discover.

There is no browser-wide button inventory in Pointer Events. Its `persistentDeviceId` can
identify a pen within a browsing session, but does not enumerate capabilities.
[InputDeviceCapabilities](https://wicg.github.io/input-device-capabilities/) describes touch
compatibility events and scrolling, without a pen button list. See the
[Pointer Events interface](https://www.w3.org/TR/pointerevents4/).

Preferences offers **Detect my pen** when the host exposes WebHID. It asks the user to choose a
digitizer (`usagePage=0x0D`), then reads WebHID's parsed descriptor collections from every
returned interface. A touch interface can be listed before the pen interface on the same device. It never calls
`open`, receives input reports, sends reports, or uses vendor/product IDs. Input report usages
Barrel Switch (0x44), Secondary Barrel Switch (0x5A), Eraser (0x45), Invert (0x3C), In Range
(0x32), and Tip Pressure (0x30) describe capabilities before a button is pressed. Padding, finger and puck collections do not count as pen capabilities. A digitizer descriptor can describe several compatible pens;
these are supported capabilities, not proof that the pen in hand has every button. In Range
support is not proof of hover. Descriptor discovery never manufactures a last pen sample.

WebHID is an optional Chromium desktop capability (Chrome and Edge); browser policy and device
permissions can prevent detection. Linux uses hidraw; device permissions can limit access.
Chromium has no blanket Digitizers-page blocklist rule. Windows gives Raw Input Manager
exclusive input access to pen digitizers, so direct input reports cannot be relied on. Its HID
backend falls back to a handle with no read/write access and still obtains preparsed descriptor
information. Descriptor discovery does not need input access or an open WebHID connection.
If the selected interface exposes no pen usages, Preferences says it could not read a pen
descriptor; it never guesses from the device's name or a vendor interface.

Sources checked on 2026-12-03:

- [Chrome WebHID documentation](https://developer.chrome.com/docs/capabilities/hid)
- [USB HID Digitizer usage definitions](https://www.usb.org/sites/default/files/hut1_21_0.pdf)
- [WebHID blocklist](https://github.com/whatwg/hid/blob/main/blocklist.txt)
- [Chromium Windows HID enumeration and OpenDevice fallback](https://chromium.googlesource.com/chromium/src/+/main/services/device/hid/hid_service_win.cc)
- [Windows exclusive HID clients](https://learn.microsoft.com/en-us/windows-hardware/drivers/hid/hid-architecture#hid-clients-supported-in-windows)
- [WebHID discussion of Windows digitizer access](https://github.com/whatwg/hid/issues/125)

For a future native implementation, libinput's `libinput_tablet_tool_has_button(tool,
BTN_STYLUS)` and `BTN_STYLUS2` report supported barrel buttons before their first press, once
the tool enters proximity. `libinput_tablet_tool_get_type` identifies an eraser tool; eraser
button mode capabilities can distinguish firmware buttons that virtually invert the pen.
These capabilities still depend on what the driver and tool expose. No native discovery path
is implemented here. See [libinput tablet events](https://wayland.freedesktop.org/libinput/doc/latest/api/group__event__tablet.html)
and [tablet eraser buttons](https://wayland.freedesktop.org/libinput/doc/latest/tablet-support.html).
