# A tour of the window

This page names the parts of the SolidCraft window and says what each one is for. It is all you
need to find your way around before you model your first part.

<img class="dark-ui" src="../media/ui-tour/window.png" alt="The SolidCraft window with the sample plate open, its parts numbered 1 to 8">
<img class="light-ui" src="../media/ui-tour/window.light.png" alt="The SolidCraft window with the sample plate open, its parts numbered 1 to 8">

**1** Title bar · **2** Toolbar · **3** Browser · **4** Viewport · **5** Axis view ·
**6** Navigation bar · **7** Timeline · **8** Command search

## Moving around the view

Drag with the right mouse button to orbit (turn the model), drag with the middle button to pan
(slide it), and turn the wheel to zoom in or out at the pointer. The house above the axis view
takes you back to the Home view.

<video src="../media/ui-tour/navigate.mp4" autoplay loop muted playsinline controls width="100%" aria-label="Orbiting the sample plate with a right drag, panning with a middle drag, zooming with the wheel, then clicking Home"></video>

If you are used to another CAD application, you can switch to mouse buttons that work like it in
**Preferences › Navigation › Mouse mapping**.

## 1. Title bar

The bar across the top of the window. On the left are the File menu (New, Open, Save, Export…),
undo and redo, the Home tab, which is the start page, and one tab for each open design. A dot on a
tab means the design has changes you haven't saved. On the right are Report a bug, Help (?) and
Preferences.

## 2. Toolbar

The toolbar, or ribbon, holds the commands. Its tabs (MODEL, SURFACE, ASSEMBLE, INSERT, INSPECT,
MANAGE, VIEW and SHEET METAL) each group the commands for one kind of work into labelled sections.
Click a section's name to see all of its commands. A SKETCH tab appears while you are drawing a
sketch.

## 3. Browser

The panel on the left lists everything in your design as a tree: its sketches, bodies,
construction planes, components and joints. Click the eye at the end of a row to show or hide that
item, and right-click a row for the things you can do with it.

## 4. Viewport

The large area in the middle, where the model is drawn.

- **Click** to select a face, edge, sketch or body. Hold Shift or Ctrl and click to add more.
- **Drag** a box to select several items at once.
- **Hold the left button still** for half a second, or right-click and choose **Select Other…**,
  to pick something hidden behind something else.
- **Right-click** for a menu of common commands and of what you can do with the item under the
  pointer.

## 5. Axis view

The small X, Y and Z arrows show which way the model is facing. Click an arrow's tip to look
straight along that axis, for example straight down from the top.

## 6. Navigation bar

Buttons for the view, among them Home and the View menu.

## 7. Timeline

Along the bottom of the window, every feature you add (a sketch, an extrude, a fillet…) appears
in order. This is the design's history: it is what makes SolidCraft parametric.

- **Double-click** a feature to change it.
- **Drag the marker** back to see the design as it was at that step.
- **Drag a feature** to a new place to change the order.
- Its playback buttons step through the history one feature at a time, or play it through.

[How a design is built](design-approach.md) explains the timeline in more depth.

## 8. Command search

Press **S**, or click the search field in the toolbar, and type part of a command's name, such as
"fillet". Press Enter to start the highlighted command. It is often quicker than finding the
command's button.

## Dialogs

When you start a command, its dialog opens on the right with the choices for that command, and
the viewport shows a live preview of the result. Many commands also put drag handles and a value
box on the model. Click **OK** to keep the result or **Cancel** to leave the design as it was.

## Messages

Command messages and errors appear for a few seconds at the bottom left of the view. Click there,
or choose **Help › Messages…**, to read every message from this session.

## Preferences and shortcuts

**File › Preferences** holds the theme, workspace layout, the units of new designs, the mouse
preset, the visual style and autosave. **Help › Keyboard Shortcuts** lists every key, and
**File › Keyboard Shortcuts** changes them; [Keyboard shortcuts](shortcuts.md) lists them too.

## More detail

[Window and layout reference](window-reference.md) has the rest: every preference that changes a
part of the window, the gestures for each mouse preset, the timeline and browser options, colour
themes and theme files, and settings profiles.

Next, [Sketching step by step](sketching.md#step-by-step) starts a part of your own.
