# SolidCraft compiled law surfaces

Open [the gallery](index.html) for the models, orthographic views and sections.
Use [Showcase.sc](Showcase/Showcase.sc) to open T1 and S1 together.
The .sc files retain the recipes. Kernel queries, STEP AP242 and IGES use the fitted B-splines.
Both print formats use millimetres. STL has no unit metadata.

| Case | Faces | CAD volume (mm³) | Reference (mm³) | STL triangles | Worst sampled print distance (mm) |
|---|---:|---:|---:|---:|---:|
| [T0](T0/T0.sc) | 16 | 59217.60811 | 59217.62641 | 29350 | 0.024950 |
| [T1](T1/T1.sc) | 16 | 61881.97435 | 61882.41959 | 80350 | 0.031695 |
| [T2](T2/T2.sc) | 16 | 71223.30933 | 71224.00016 | 105768 | 0.036220 |
| [T3](T3/T3.sc) | 16 | 61881.97435 | 61882.41959 | 81296 | 0.030707 |
| [S0](S0/S0.sc) | 6 | 65449.82914 | 65449.84695 | 16728 | 0.024284 |
| [S1](S1/S1.sc) | 6 | 66900.41596 | 66900.51022 | 21498 | 0.029591 |
| [S2](S2/S2.sc) | 6 | 68034.88586 | 68034.92890 | 17518 | 0.027839 |
| [S3](S3/S3.sc) | 6 | 66202.41848 | 66202.66898 | 30288 | 0.032876 |
| [S4](S4/S4.sc) | 6 | 67641.29854 | 67641.87797 | 50758 | 0.037435 |

## What was checked

Each design was saved and reopened in another Python session. A parameter edit, undo, redo,
a rejected invalid edit and restoration were checked by measurement. S1 also changed harmonic.
The CAD files were reopened in separate SolidCore processes. Their control nets and knots
were compared with the independently generated fit. Each metrics file records the results.
The mesh readers checked connectivity, orientation, volume, Euler characteristic, vertex
links and a one-to-one radial projection for these fixtures. Distances compare matching radial
positions at vertices, edge midpoints and triangle centroids. They are sampled maxima.
The tests do not cover arbitrary recipes, third-party readers, slicing or printing.
The views are software renders of each actual STL, including a section in the XY plane.
