/** @jsxImportSource solidcraft */
import { defineParams, model } from "solidcraft";

export const params = defineParams({
  rise: { type: "number", default: 36, unit: "mm" },
});

export default model(params, ({ rise }) => (
  <part id="grip" name="Grip">
    <op id="foot" command="sketch.create" name="Foot" z={0} />
    <op id="footCurve" command="sketch.spline.fit_point"
        points={[[24,0],[16,14],[0,16],[-19,10],[-24,0],[-19,-10],[0,-16],[16,-14]]} />
    <op id="endFoot" command="sketch.finish" />
    <op id="rim" command="sketch.create" name="Rim" z={rise} />
    <op id="rimCurve" command="sketch.spline.fit_point"
        points={[[15.6,0],[10.4,9.1],[0,10.4],[-12.35,6.5],[-15.6,0],[-12.35,-6.5],[0,-10.4],[10.4,-9.1]]} />
    <op id="endRim" command="sketch.finish" />
    <op id="skin" command="solid.loft" name="Grip loft" sections={["foot","rim"]} />
  </part>
));
