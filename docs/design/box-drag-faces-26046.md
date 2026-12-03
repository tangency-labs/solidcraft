# Box drag with no command selects faces (#26046): plan

This file is removed before the PR leaves draft.

1. Failing test first: with no command open, a window box around one face of a body selects that face; a crossing box selects the faces it touches; a box around a whole body still selects the body.
2. With no dialog, the marquee's accept set grows to faces as well as bodies and profiles, using the existing face branch and window/crossing rules.
3. Decide the precedence between a whole body and its faces in one box, matching what a click takes.
4. Screenshots before and after.
