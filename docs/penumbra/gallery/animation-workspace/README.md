# Animation Workspace: Linear Slide

These are native SolidCraft screenshots from the Animation Workspace. The fixture
has two component occurrences, a grounded base and a native slider joint. One
saved three-second Motion Study has keys at the start and end. The midpoint
shows the native solver's interpolated pose.

![The native timeline at its midpoint](linear-slide-mid.png)

- [Start](linear-slide-start.png)
- [End](linear-slide-end.png)
- [Watch the Animation Workspace clip (MP4)](linear-slide-workspace.mp4)

The MP4 is assembled from frames captured from the actual application window
while moving the playhead. It shows the CAD viewport and timeline; it is not
the viewport GIF/APNG exporter or Penumbra final video export.

## Updated workspace picker and timeline

These captures come from the native Linux preview at `a1c00692d9`
using software Vulkan. All four workspace cards were measured at the
same height, and selecting Animation opened the native timeline.
Scrubbing the saved three-second study moved the actual slider joint.

![The expanded workspace picker with an Animation card](workspace-picker.png)

![Animation at 1.50 seconds with a labeled ruler and visible keyframes](timeline-ruler.png)

The white diamonds show the two authored keys; the blue playhead is at
the interpolated midpoint. The CAD History transport still shows in
this capture; the follow-up addresses that separate header. This
short-study check does not qualify exact displayed poses at densely
spaced keys in long studies.

## Updated ribbon and export placement (integration preview)

Native Linux captures from the local integrated preview at
`9150ab505eb68539604d593e606b68e045c8d943`, using the same synthetic
slider and a three-second Motion Study. The timeline is directly below the
ribbon, and the export card stays below the navigation compass at both sizes.

![Animation ribbon and timeline with Penumbra export settings at 1280 × 720](integrated-ribbon-penumbra-1280.png)

![Animation ribbon and timeline with the CAD viewport in a compact 900 × 560 window](integrated-ribbon-cad-900.png)

These images document the placement in the integrated preview, not the
standalone workspace PR binary. Quick export presets and Penumbra MP4
export are downstream changes; the workspace PR retains the existing CAD
viewport export. No video export was run for these captures.
