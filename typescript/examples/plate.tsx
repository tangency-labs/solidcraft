import { defineParams, model } from "solidcraft";

export const params = defineParams({
  pitch: { type: "number", default: 20, unit: "mm", label: "Hole spacing" },
  diameter: { type: "number", default: 4, unit: "mm" },
  count: { type: "int", default: 3 },
});

export default model(params, ({ pitch, diameter, count }) => (
  <part id="plate" name="Plate">
    <box id="blank" name="Blank" size={[pitch.mul(2).add(20), 20, 5]} />
    <hole id="drill" name="Drill" at={[10, 10, 5]} d={diameter} />
    <linearPattern id="row" name="Row" seed="drill" count={count} dx={pitch} />
  </part>
));
