/** @jsxImportSource solidcraft */
import { defineComponent, defineParams, model, ref as handle } from "solidcraft";

export const params = defineParams({ opening: { type:"number", default:45, unit:"deg" } });

const Tray = defineComponent({
  name: "Tray", box: { corner:[0,0,0], length:60, width:40, height:8 },
  ports: { rim: { kind:"frame", point:[0,0,8], x:[0,1,0], z:[1,0,0] } },
});
const Lid = defineComponent({
  name: "Lid", box: { corner:[0,0,0], length:60, width:40, height:3 },
  ports: { hinge: { kind:"frame", point:[0,0,0], x:[0,1,0], z:[1,0,0] }, shell:{kind:"body"} },
});
const base = handle(Tray);
const cover = handle(Lid);

export default model(params, ({ opening }) => (
  <assembly id="case">
    <component id="tray" source={Tray} ref={base} grounded />
    <component id="lid" source={Lid} ref={cover} />
    <revolute id="hinge" parent={base.rim} child={cover.hinge} angle={opening} />
  </assembly>
));
