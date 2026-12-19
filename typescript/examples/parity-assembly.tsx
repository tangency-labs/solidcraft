/** @jsxImportSource solidcraft */
import { defineParams, model } from "solidcraft";

export const params = defineParams({
  pitch: { type: "number", default: 32, unit: "mm", min: 20 },
  height: { type: "number", default: 6, unit: "mm" },
});

export default model(params, ({ pitch, height }) => (
  <assembly id="fixture">
    <native id="mount" command="component.create" params={{name:"Mount",activate:true}} />
    <native id="leg" command="component.create" params={{name:"Leg",parent:"Mount",activate:true}} />
    <native id="pad" command="sketch.create" params={{name:"Pad",plane:"XY"}} />
    <native id="outline" command="sketch.rectangle.center" params={{center:[0,0],corner:[8,12]}} />
    <native id="close" command="sketch.finish" params={{}} />
    <native id="foot" command="solid.extrude" params={{sketch:"Pad",distance:height,body_name:"Foot"}} />
    <native id="mountScope" command="component.activate" params={{component:"Mount"}} />
    <native id="pair" command="solid.pattern.rectangular"
        params={{components:["Leg"],dir1:[1,0,0],spacing1:pitch,count1:2}} />
    <native id="rootScope" command="component.activate" params={{component:"root"}} />
    <native id="secondMount" command="occurrence.copy" params={{component:"Mount",translate:[0,48,0]}} />
  </assembly>
));
