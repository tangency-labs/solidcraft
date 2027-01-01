# Scene overview and Shot editor

The Scene overview replaces the old Scene page. Entering Render with no selection,
clearing the selection, or selecting nothing opens Scene. Selecting a saved shot
opens its Shot editor; the other editors retain their existing adapters during the
selection-based Inspector migration.

Scene follows E1: Stages (Look, Light, Frame, Output), Ready to render, Reminders.
Each stage row summarises current state and navigates through the view commands.
Look opens the object/appearance stage, Light selects Environment, Frame selects
the current saved shot, and Output selects Output. Check now and Render shot use
the same request and command adapters as the stage bar. Open Check opens the
existing diagnostics editor because this branch has no Check selection kind.
The check summary distinguishes unchecked, current and stale results. Renderer
setup progress, failures, unavailable hosts and offline reasons remain visible.
All shots shows the saved-shot count and stays faded with the unavailable queue
reason; it never silently starts an individual render.

Shot follows E7: Name; changed-camera banner and Update/Revert/duplicate/remove;
Camera; Lens (GPU); Exposure; Frame. Camera contains projection, FOV, distance in
subject-size units, target XYZ, yaw/pitch/roll, Frame subject and Look at selection.
Camera controls save through render.settings.set and apply through render.camera.set;
navigation alone leaves the camera changed banner until Update shot or Revert.

The camera can be lined up with the product. Click **Face** or **Reference**, then the model in
the picture: a flat face to look squarely at, and a straight edge, a round face for its axis or
two corners as the reference. Esc leaves the box. A pick alone changes nothing. **Look
squarely** turns the camera square to the face, with the reference running across or up the
picture. **Level only** keeps the line of sight and changes the roll. **Keep uprights straight**
turns the camera about its target until the line of sight is square to the reference, which then
runs up the picture, so edges along it stay parallel in perspective too. An arrow in the picture
shows the way the reference runs; the button at its tip turns it round. A reference that points
straight at the camera is refused and the shot stays as it was. Each step is one undo step. The
picks are kept while the shot and the model stay and are saved nowhere.

**Shift right** and **Shift up** move the picture in the lens plane without moving or tipping
the camera, as a share of the picture's height (up to 100 % either way). The shift is saved with
the shot's camera and is the same in the preview, in picking and in every renderer. A shot saved
without one opens with none, and Frame subject clears it.
Remove always uses the shared confirmation and checks for stale document state.

**Focus on** in Lens takes a face, an edge or a corner clicked in the picture and sets the focus
distance to its depth along the line of sight; the camera stays where it is. With depth of field
on, a line shows where the focus plane cuts the box around the product, and the lens chip shows
the distance. Aperture and focus distance are in the design's unit.

Lens values are saved to the selected shot's GPU job while retaining its other
options. Depth of field needs GPU path tracing and perspective; aperture and focus
distance remain visible when disabled. Raster exposure and orthographic FOV stay
faded with reasons. Changing to orthographic while saved depth of field is enabled
is rejected by the existing settings validation; disable depth of field first.
Frame retains aspect presets and transient composition guides. Size is read-only;
Edit in Output selects Output, the home of image dimensions.

These two editors use the shared workspace header without the old setup form,
page switcher or pinned job footer. Explicit native-studio resource reviews remain
in the library card, keeping Scene limited to orientation and readiness. The
shared section_method component supplies method badges, with a gallery sample.
New copy is in assets/locales/en.json, ja.json, zh.json, de.json and ko.json.

The Shot Target uses the shared number_fields row cells with equal widths. The
Projection row uses the kit's base label column to leave room for both full
projection labels, and the distance label is shortened to Distance. Layout
regression coverage checks every editor widget at 350 and 320 points of content
width, including disabled controls, equal Target cells and untruncated labels.

Validation uses headless egui harnesses and focused render tests. No running-app
visual review or GPU-device verification is claimed by this change.
