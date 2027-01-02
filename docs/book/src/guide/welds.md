# Welds

The Weld tool lays weld metal where two parts meet, writes the welding symbol for it, and keeps both up to date when the
parts change. A weld is no feature on the timeline: it is listed in the **Welds** folder of the browser as W1, W2 and so on.

## Place a weld

1. Open **WELDMENTS → CREATE → Weld**.
2. Click the joint: the edge where two parts meet, or a face of each part. The panel proposes the type that fits the joint;
   choose another at the top if you want one. Under the type it says what to click.
3. Set the size and the rest. The view shows the weld as it will be built.
4. **OK** places the weld and closes the panel. **New weld bead** places it and keeps the settings for the next one. While you
   edit a weld that is there already, OK changes it and it keeps its number.

Clicks on joints that do not touch each other give one weld each. Clicks that need different weld types are listed as rows,
each with its own settings, and OK places them all in one undo step.

Where a plate steps back at the end of a fillet's joint and your size does not fit on the narrow part, one click gives two
welds: your size on the wide part, and the largest size that fits on the narrow part. The panel lists both with their sizes.
Each has its own number and symbol, and you can edit it on its own.

| Type | What to click |
|---|---|
| Fillet | the edge where the parts meet, or a face of the standing part |
| Butt / groove | one bevel or one face in the gap; the groove is read from the plates |
| Edge | an edge or a face at the flush ends of two plates |
| Plug / slot | the hole or slot: its wall, its rim, or the plate round it |
| Spot | the top sheet, where each spot goes |
| Seam | the top sheet once for a seam along the nearest edge or round a tube, or its start and its end |
| Stud | the foot of a stud that is there; a click on a bare plate opens [Weld-on Parts](#weld-on-parts) |
| Surfacing | the face to build up |
| Contact surface | one part, then the other: the whole area between them is welded, drawn as a line round its rim |
| Tack | the joint, or the corners and sketch points where the tacks go |

Fillet, butt, edge, surfacing and tack welds can also follow the lines of a sketch, with no parts at all.

## Size and shape

- The panel opens with a size that suits the parts: a fillet on sheet metal takes the sheet's thickness, a spot weld a
  diameter for the thinner sheet.
- A size that does not fit is refused with the largest one that does. A gap wider than the standard lets a weld bridge is
  refused too, with the gap named; a smaller one is filled and told.
- **Size up to** takes the size from the model: click the button beside a fillet's size, then the edge, face or corner the weld
  should reach. It is measured once.
- **Face**: Flat, Convex or Concave, with its height or depth. **Blend toes** rounds the face into the parts. **Different shape
  per half** gives a fillet's two halves a face each.
- **Both sides** lays the weld on the other side of the joint too. That side can have a weld of its own, with another type, size,
  face and lengths.
- **All around** goes round the whole foot. If the weld cannot close, the symbol has no circle and the panel says why.
- **From/To** welds a part of the joint. **Intermittent** lays lengths with a pitch, chain or staggered, and works on
  every joint shape a fillet, butt, edge or seam weld is laid on.
- With From/To on, **From** and **To** also take a face, a corner or a plane, each with an offset. The weld then ends there when the
  parts change.
- **Ends**: Square, Tapered or Rounded, and the last end can differ from the first.
- At a corner of the path the panel lets you choose how the weld goes round it. In the view, click the corner itself to change
  that corner alone.
- A **resistance seam** is laid as one band or, with **Laid as: Row of spots**, as single spots. **Projection** welds have round,
  long or ring projections.
- In the root of a butt weld you can ask for a backing run, a melt-through or a backing strip, and mark a consumable insert or a
  spacer.
- The arrows in the view change a size too: drag the one at the throat, leg, height or depth, or a stud's diameter.
- **Personal presets** keeps the panel's settings under a name (**Save new**) and fills them in again when you choose it. Presets are in your
  profile, for all designs.
- **Fillet on top** adds a fillet over the groove of a T joint: one weld with one symbol.
- **Rows along** turns the rows of a surfacing layer to a straight edge you pick. Click a sketch's contour as well, and the layer lies
  only inside it.
- **Angle from** gives a floating weld the angle of a plane, a face or an edge. It is read once.
- **Joins** names the parts the weld lies on; one it found by itself is marked "(found)". Not the part you meant? Pick a face of each
  of the two parts instead.
- **Depth changes along the joint** gives a partial butt weld another depth at each place you add; it runs straight from one to the next.
- The notices compare a groove with the shapes ISO 9692-1 or AWS D1.1 gives for the plate's thickness.

What the panel cannot build it does not offer, or shows greyed with the reason. **Notices** lists what the weld does differently
from what you asked, and the limits of the standard it passes.

## When the parts change

- A weld follows its parts. It is built again only when its own settings or its parts change, beside the window: you can go on
  working, and the status line says when it is ready.
- A part that is welded moves together with the parts welded to it.
- Suppress a part and its weld goes with it, and comes back with it. When a joint is gone, the weld turns red in the folder
  with the reason, and keeps its last shape until you repair or delete it.
- Copies, patterns and mirrors of welded parts take their welds along, each with a number of its own.
- The finished beads are saved in the design file, so a design with many welds opens with them.

## The Welds folder

Right-click a weld, its bead or its symbol for **Edit Weld**, **Suppress**, **Show/Hide** and **Delete**. The **Weld** submenu has the
rest; the folder's own menu has its rest under **Welds**:

- **Weld Like This** makes a new weld with the same settings.
- **Rename Weld**: `W12` changes the number; any other name is shown in place of it. **Renumber Welds** numbers all of them again.
- **Hide Bead** and **Hide Symbol** hide one without the other.
- **Next Weld** and **Previous Weld** go from weld to weld and frame each.
- **Review Mark**: Draft, Checked or Approved, for your own review.
- **Edit Welds** with several picked: a box shows **Different** where they differ, and only what you change reaches them. A size
  too large for one of the joints is listed with the one that fits, and can be used instead.

The folder can be grouped by type and size, by process, by review mark or by status, the failed welds first. An eye on a group hides its
beads. **Isolate** leaves only the beads of the welds picked; the parts stay, and **Exit Isolation** brings the others back. When a weld touches another one with the same
settings, the panel offers to **Fuse** them into one.

## Check the welds

**Weld Check** (Solid → Inspect) colours every bead: green is fine, yellow has a notice, red does not build. The list under the legend says
what it found, and a button there goes to the weld. See [Solid features](features.md) for what it reads.

## The symbol

The symbol is made from the weld: its size, lengths, face, process and whether it goes all round. Drag it to another place, or drag its
arrowhead along the joint. A click on the symbol in the panel opens **Define weld**, with the process, quality level, position,
WPS, filler, treatment and tests, which stand in the tail or are kept with the weld.

- **Set values on the symbol alone** changes what the symbol says and leaves the bead as it is; the panel tells the difference.
- Several equal welds can share **One Symbol with Several Arrows**; **Separate Symbols** undoes it.
- The look of the symbols (colour, line, lettering, a bend in the arrow line, the tail's items below each other) is set for
  one weld or for the whole design.
- **Document Settings → Standards → Weld symbol standard** in the Browser sets the standard for
  all welds in this design. If one weld cannot switch, none changes.
- **Preferences → Design → Weld symbol standard** supplies the initial choice for designs without their own standard: ISO 2553 (A or B), AWS A2.4,
  JIS Z 3021, GB/T 324 or GOST 2.312-72. Welds that are there keep theirs.
- **Backing run welded**: Before or After the groove, which the symbol shows.

## Welds in renders

The beads are in the pictures of the RENDER tab too, smooth and in the colour they have in the design view.

## Welds as bodies

Beads are drawn, but they are no bodies: they are not in the body list, in the mass or in an exported file. **Convert to Bodies** in the
Welds folder makes a body of each. The bodies stand in a folder by weld type and go into STEP. They do not follow the weld any more, but its record stays in the folder.

## Plan the tests

**Testing** in Define weld proposes how much of the weld to test, by Table 24 of EN 1090-2 for the design's execution class. You choose what kind of
joint it is; nothing is entered until you take the proposal over.

## Weld procedures and fillers

Your own weld library keeps welding procedures (WPS) and fillers in your profile. The Welds folder's menu opens the form to
enter them. In the panel, **Weld procedure** lists the procedures that cover the weld, and says what one does not cover; **Apply** takes its settings. What the
library says is compared as you typed it, and never blocks a weld.

## Test results

After a test, a weld's menu under **Test Results** enters Accepted, Repaired or Rejected with today's date. **Edit Weld**, Testing, has the method, the date, the report
number and a remark as well. Weld Check shows a rejected weld red and a repaired one yellow.

## Weld-on Parts

**WELDMENTS → CREATE → Weld-on Parts** places a stud, weld nut, weld screw, earth tab, insulation pin or boss together with its weld. The part is a
standard part with a row in the bill of materials.

1. Find the part: type a name, a standard or a size, or pick a group, and click its picture. Then set a listed size or **Custom**, and the
   length.
2. Click the places: flat faces, the rim or wall of a hole, or sketch points on a face. Or click one place and arrange a row, a grid or a
   circle from it.
3. **OK** places the parts. A place where the part does not fit is left out, with the reason.

Clicks on a bare flat face become points in one sketch on that face, with dimensions to the plate's edges. All weld-on parts on the face
share it. The sketch and the joints that seat the parts hide themselves; their eyes show them again. Change a dimension there to move a part.

In the history the parts of one **OK** are one step. Double-click it to change all of them, or one part in the view to change that one alone:
the weld follows. Deleting the part deletes its weld.

## Lists and imports

- **Export Welds** in the Welds folder's menu writes the welds as a list in CSV or JSON: number, type, sizes, lengths, process, mass and more. The mass needs
  a density on the weld. The same menu has the **Inspection Sheet**, one row a weld with empty fields for the visual test; the **Filler
  List**, length and mass for each filler; and the **Test Lots**, how much of each WPS's welds to test.
- **Weld Table** in the same menu gives one row a weld with totals for each type and filler. **Show welds** in the Bill of Materials window lists
  them under the parts, with the mass of the parts, of the weld metal and of both.
- **Import Weld Points** in the Welds folder's menu reads resistance spot welds from a CSV file. Say whether the points lie on the
  top sheet's outer face or between two sheets, and what to do with a spot that is there already. Rows that do not fit are listed with the reason.

Every option by its name in scripts, with the exact values, is in the developer's page `docs/weld-tool.md`.
