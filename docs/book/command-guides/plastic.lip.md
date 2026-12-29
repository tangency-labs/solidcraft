A lip raises a ridge around the opening of a case to locate its lid. Choose **Groove** to cut a recess into the rim of the mating part.

#### Before you start

Look at the top of an open box. The **rim face** is the narrow, flat strip across the tops of its walls. Its inner edge goes around the opening and its outer edge follows the outside of the box. Click the strip between those edges, highlighted in orange below.

![Open box with the narrow top face of all four walls highlighted in orange](../generated/lip-rim.png)

#### Try it on an enclosure

1. Make a box **80 mm long, 50 mm wide and 30 mm high**.
2. Open **Shell**, select the box's top face, set **Direction** to **Inside** and **Thickness** to **2 mm**, then confirm. The box is now open on top.
3. Open **Lip** and click the narrow top face of one wall for **Rim face**. One pick selects the continuous face around the opening.
4. Choose **Type → Lip** and **Rim Edge → Outside**. Set **Width** to **1 mm** and **Height** to **2 mm**, then confirm.

![Box with a raised lip along the outer half of the rim and a flat ledge beside the opening](../generated/lip-result.png)

The raised lip is highlighted in orange. It stands 2 mm above the 1 mm wide ledge left beside the opening.

#### Options

| Choice | Effect |
| --- | --- |
| Type | **Lip** adds a ridge to this part. **Groove** cuts a channel into it. |
| Rim Edge | **Inside** follows the edge next to the opening. **Outside** follows the outside perimeter. |
| Width | Sets how far the band extends across the rim from the chosen edge. Type it, or pull the arrow across the rim in the model. |
| Height | Sets how far the lip rises above the rim, or how deep the groove is cut. Type it, or pull the arrow out of the rim. |
| Clearance | For **Groove**, adds room to the width and depth for the mating lip. Leave it blank to use the rule assigned to the body. If the body has no rule, SolidCraft uses the active rule. With neither rule, clearance is zero. |

#### If the face is refused

The top face of a solid box has no opening. Use **Shell** and pick the face you want to open. If the box is already hollow, zoom in on the top of a wall. The floor inside the box and the vertical faces of the walls cannot serve as its rim.

#### See also

- {{#command solid.shell}} opens the box and sets its wall thickness.
- {{#command plastic.manage_rules}} sets the groove clearance available from a plastic rule.
