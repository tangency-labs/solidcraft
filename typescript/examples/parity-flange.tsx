/** @jsxImportSource solidcraft */
import { defineParams, model } from "solidcraft";

export const params = defineParams({
  thickness: { type: "number", default: 8, unit: "mm" },
  qty: { type: "int", default: 6 },
});

export default model(params, ({ thickness, qty }) => (
  <part id="mount">
    <native id="stock" command="solid.cylinder"
      params={{ name: "Disc", body_name: "Flange", radius: 30, height: thickness, base: [0,0,0] }} />
    <native id="shaft" command="solid.hole"
      params={{ name: "Bore", targets: ["Flange"], diameter: 18, position: [0,0,thickness] }} />
    <native id="bolt" command="solid.hole"
      params={{ name: "Bolt", targets: ["Flange"], diameter: 5, position: [21,0,thickness] }} />
    <native id="circle" command="solid.pattern.circular"
      params={{ name: "Bolt circle", features: ["Bolt"], axis: {origin: [0,0,0], dir: [0,0,1]}, count: qty }} />
  </part>
));
