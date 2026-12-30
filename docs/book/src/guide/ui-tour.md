# A tour of the window

The quickest way to learn the window is to build something in it. This page walks you through a
first part, a plate with a hole and rounded edges, and introduces each part of the window as you
need it. It takes about five minutes.

## The window at a glance

<img class="dark-ui" src="../media/ui-tour/window.png" alt="The SolidCraft window with the sample plate open, its parts numbered 1 to 8">
<img class="light-ui" src="../media/ui-tour/window.light.png" alt="The SolidCraft window with the sample plate open, its parts numbered 1 to 8">

1. **Title bar**: the File menu, undo and redo, and a tab for each open design.
2. **Toolbar**: the commands, grouped into tabs such as Model and Sketch.
3. **Browser**: everything in your design as a tree; the eye on a row shows or hides it.
4. **Viewport**: the model. Click to select; right-click for a menu. On a face, an edge or a
   body the everyday commands come first, and the others are under **Select**, **Modify**,
   **Inspect**, **Find in** and **Export**.
5. **Axis view**: which way the model faces; click an axis tip to look along it.
6. **Navigation bar**: buttons for the view, among them Home and the View menu.
7. **Timeline** (History): every step of the design, in order.
8. **Command search**: press **S** and type a command's name.

## Moving around the view

Drag with the right mouse button to orbit (turn the model), drag with the middle button to pan
(slide it), and turn the wheel to zoom in or out at the pointer. The house above the axis view
takes you back to the Home view.

<video src="../media/ui-tour/navigate.mp4" autoplay loop muted playsinline controls width="100%" aria-label="Orbiting the sample plate with a right drag, panning with a middle drag, zooming with the wheel, then clicking Home"></video>

If you are used to another CAD application, you can switch to mouse buttons that work like it in
**Preferences › Navigation › Mouse mapping**.

## Build your first part

**1. Start a design.** On the start page, click the tile for a new design in millimetres. A new tab
opens in the **title bar** at the top of the window.

**2. Start a sketch.** A part starts as a flat drawing. In the **toolbar**, on the **Model** tab,
click **New Sketch**. The three origin planes light up as the pointer passes over them; click the
flat one (Top). The view turns to face it, and the toolbar switches to the **Sketch** tab.

**3. Draw the plate.** Click **Rectangle**, then click the origin (where the coloured axes meet)
for the first corner. Type **60**, press **Tab**, type **40**, and click to place it.

**4. Draw the hole.** Click **Circle**, click a centre inside the rectangle, type **12** for the
diameter and click. Press **Esc** to put the tool away. Each value you typed is now a dimension
on the sketch.

<img class="dark-ui" src="../media/ui-tour/walk-draw.png" alt="A sketch with a 60 by 40 mm rectangle and a 12 mm circle inside it, the Sketch tab open in the toolbar">
<img class="light-ui" src="../media/ui-tour/walk-draw.light.png" alt="A sketch with a 60 by 40 mm rectangle and a 12 mm circle inside it, the Sketch tab open in the toolbar">

**5. Finish the sketch.** Click **Finish Sketch**, at the right end of the toolbar or in the panel
on the right. Two things appear: **Sketch1** in the **browser** on the left, and its icon in the
**timeline** along the bottom. Drag with the right mouse button to look at the sketch from an
angle.

**6. Extrude.** On the **Model** tab, click **Extrude**, then click inside the rectangle, away from
the circle. The **dialog** for Extrude opens on the right, and the **viewport** shows a preview of
the result. Type **12** for the distance and press **Enter**. The circle becomes a hole through
the plate.

<img class="dark-ui" src="../media/ui-tour/walk-extrude.png" alt="The Extrude dialog open on the right, with a 12 mm preview of the plate and its hole in the viewport">
<img class="light-ui" src="../media/ui-tour/walk-extrude.light.png" alt="The Extrude dialog open on the right, with a 12 mm preview of the plate and its hole in the viewport">

**7. Round the edges.** Click **Fillet**, then click the four edges around the top of the plate.
Each one lights up as you pick it. Type **3** for the radius and press **Enter**.

<img class="dark-ui" src="../media/ui-tour/walk-fillet.png" alt="The Fillet dialog with four top edges selected and a 3 mm radius typed">
<img class="light-ui" src="../media/ui-tour/walk-fillet.light.png" alt="The Fillet dialog with four top edges selected and a 3 mm radius typed">

That's the part. The browser now lists **Body1**, and the timeline shows the three steps that made
it: Sketch1, Extrude1 and Fillet1.

<img class="dark-ui" src="../media/ui-tour/walk-done.png" alt="The finished plate with a hole and rounded top edges; the timeline shows three steps">
<img class="light-ui" src="../media/ui-tour/walk-done.light.png" alt="The finished plate with a hole and rounded top edges; the timeline shows three steps">

**8. Change it.** In the timeline, double-click the second icon (Extrude1). Its dialog opens again
with the values you gave it. Type **20** and click **OK**. The plate gets thicker, and the fillet
is built again on the new shape. Every step in the timeline stays editable like this.

<img class="dark-ui" src="../media/ui-tour/walk-edit.png" alt="Edit Extrude open from the timeline, with the distance changed to 20 mm">
<img class="light-ui" src="../media/ui-tour/walk-edit.light.png" alt="Edit Extrude open from the timeline, with the distance changed to 20 mm">

**9. Save.** Choose **File › Save** and give the design a name. Designs are saved as `.sc`
files.

## A few more things worth knowing

- **Undo** is in the title bar, next to the File menu.
- **To navigate by name**, right-click the XYZ axes in the corner of the view and choose
  **View Cube**. Click a face to look straight at that side of the model. Drag the cube to
  reveal other faces. To switch back, right-click the cube and choose **Axes**.
- **Command search**: press **S** anywhere and type part of a command's name, such as "fillet",
  then press Enter. It is often quicker than finding the button.
- **To pick something hidden behind something else**, hold the left button still for half a
  second, or right-click and choose **Select Other…**.
- **Messages** from commands show for a few seconds at the bottom left of the view. Click there,
  or choose **Help › Messages…**, to read them all again.
- **File › Preferences** holds the theme, the units of new designs, the mouse preset and autosave.
  **Help › Keyboard Shortcuts** lists every key.

## Next

- [Sketching and constraints](sketching.md): pin the hole's position with dimensions, and the
  other sketch tools.
- [Solid features](features.md): Extrude, Shell, Fillet, Hole, Pattern and the rest.
- [Window and layout reference](window-reference.md): every preference that changes a part of
  the window, the gestures for each mouse preset, colour themes and settings profiles.
