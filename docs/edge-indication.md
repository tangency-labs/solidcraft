# Edge indications (#37705)

An edge indication says how far an edge the drawing gives no shape may be from sharp: a burr or a
passing allowed, an undercut required, or either. It follows ISO 13715 and belongs to the sheet. It
never changes the model.

`solidcraft_geom::edge_indication` holds what is asked of the edge and draws its symbol. It knows no
model, view or sheet, so an indication on the model (#36560) can use the same record.
`solidcraft_doc::drawing::edge_indication` places one on a view and points it at an edge.

## What it holds

- One limit with its sign, or an upper and a lower limit.
  - `plus`: material may stand past the edge up to the size, and none may be missing.
  - `minus`: material is taken off up to the size, and none may stand past the edge.
  - `either`: up to the size both ways.
  - Two limits carry their own signs. Neither is 0: a limit of 0 is the one-limit form.
- The direction the burr or the undercut goes on paper: horizontal, vertical, or left open.
- Whether it holds all round the outline shown.
- The edge, by name, and where on it the leader ends (`along`, 0 to 1). Without `along` the leader
  ends at the point of a straight edge nearest the symbol, or in the middle of a curved one.
- The place of the symbol, in paper millimetres from its view's centre.

Limits are saved in millimetres, above 0 and at most 1000 mm. The sheet writes them in the
drawing's units and number format, with up to four decimals and a real minus sign (U+2212). A limit
that rounds to zero there, or two that round to the same number, are refused when they are entered.
If a later change of units causes it, `drawing.check` reports the indication and the sheet leaves it
out. It can still be moved, but takes another edge only together with limits the sheet can write.

## Commands

`drawing.edge_indication.add`, `.edit`, `.inspect` and `.remove`. Moving, deleting, and copying a
view to another sheet work as for the other annotations. In the app: Edge Indication, in the menu of
the Symbols group on the Annotate tab.

The symbol moves with its view, and its leader follows the edge when the part changes. When the edge
is lost, ambiguous or suppressed, the symbol stays without its leader, and `inspect`,
`drawing.check` and the card report it until the edge is back or another is picked. Turning the view
by a quarter swaps horizontal and vertical; other angles leave the direction as it was.

A deferred drawing shows the symbol and its leader as they last were. Until `drawing.update`,
`drawing.check` lists it as out of date with its view and says nothing of its edge.

## The symbol

The sizes were read from the 2000 edition of ISO 13715, through the freely published Indian
adoption IS 15726:2006. The 2017 edition was not compared, so this makes no claim of conformance to
either.

- Lines are a tenth of the lettering height wide, the leader too. Each leg is √2 times the lettering
  height over its outside, within the rounding of the standard's table.
- The gap between lines, and between a line and a text, is two line widths.
- Without a direction the limits stand in the angle. Horizontal puts them past the end of the lower
  leg, vertical above the upright one. The upper limit is always above the lower.
- The all-round circle is where the leader meets the reference line. The standard draws it without a
  size: 0.22 of the lettering height as the radius was measured off its figure.

These are our own choices:

- The baselines of two limits are 1.3 lettering heights apart.
- For an edge to the right of the symbol, the leader leaves from the right end of the reference
  line. The line then reaches under the limits, so the leader does not cross them.
- The arrowhead is the one of a feature control frame's leader.

## Not covered

- A sign without a size, and collective indications beside the title block.
- An indication for only part of an edge's length.
- The outline of a curved face: only edges of the model can be pointed at.
- Views that show another state of the model than the open design has now: of another design, a
  configuration or a position of their own, exploded views and flat pattern views. The edge is read on
  the open design, so the leader would end in the wrong place. A new indication there is refused; one
  whose view is changed to such a view keeps its record, is left out of the sheet and is reported.
- Whether the edge is an outside or an inside one is not checked, so a direction can be given where
  the standard gives it no meaning.
- Whether an all-round indication is on a section is not checked. The 2000 edition does not allow
  it there.
