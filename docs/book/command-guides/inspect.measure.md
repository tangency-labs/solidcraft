Use Measure to check the size of one item or the distance between two items.
For a pair of cylindrical faces, you can compare the spacing of their axes
with the shortest distance between their walls.

#### Before you start

Open **Sample Plate** from the [start page](../guide/getting-started.md#the-start-page).
The raised cylinder in the middle is the *boss*. The hole through it is the
*bore*. Tilt the view so you can see both the outside of the boss and the
inside of the bore.

With nothing selected, press **I** to open **Measure**. Leave **Spacing of
several holes** and **Area inside several edges** off for these two-item
measurements.

#### Which distance do you need?

| Result | What it measures on these faces | Use it to check |
| --- | --- | --- |
| **Center to center** | The distance between the two axes | How far apart to drill two holes |
| **Min** | The shortest distance between the faces | How much material separates the walls |
| **Max** | The distance between the two farthest points | The diagonal span from one end of a hole to the opposite end of the other |

#### Try it on the Sample Plate

1. The boss has a diameter of 24 mm and the bore has a diameter of 12 mm.
   Predict the wall thickness. Which result should be zero?
2. Click the curved outer face of the boss, then the curved inner face of
   the bore. Pick each face away from its circular edges.
3. Read **Center to center** and **Min** for the same pair. The axes coincide,
   so **Center to center** should be **0 mm**. For **Min**, subtract the
   bore radius from the boss radius. The wall is 12 mm − 6 mm = **6 mm** thick.
4. Click the inside wall of one of the two smaller mounting holes. This
   starts a new pair. Click the inside wall of the other mounting hole.
   **Center to center** should now read **56 mm**. For **Min**, subtract
   both hole radii from that spacing. Expect 56 mm − 4 mm − 4 mm = **48 mm**.

#### Tips and common mistakes

- Select a result row to show that distance on the model. You can switch
  between results without picking the faces again.
- A zero axis distance alone tells you nothing about wall thickness. Here
  **Min** gives the thickness because the bore and boss share an axis and
  overlap in height. On another part, the shortest path may cross empty space.
- If Measure marks a distance as approximate, keep that qualification when
  you report the value.

#### See also

Use {{#command inspect.section}} to cut a view through the bore and see the
material on either side.
