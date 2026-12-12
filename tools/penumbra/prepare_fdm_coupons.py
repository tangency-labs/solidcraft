"""Create three self-contained CAD coupons for the native FDM validation."""
from pathlib import Path
import argparse
import subprocess
import json
from fdm import Layer,authored

def cad(cli,command,params,opened=None,save=None):
    cmd=[cli,"exec"]
    if opened is not None:cmd+=["--in",str(opened)]
    if save is not None:cmd+=["--save",str(save)]
    result=subprocess.run(cmd+[command,json.dumps(params)],capture_output=True,check=True,text=True,timeout=45)
    return json.loads(result.stdout)

def prepare(cli,out):
    out.mkdir()
    body="Printed PLA coupon"
    base=out/"base.sc"
    plastic=out/"plain-pla.sc"
    cad(cli,"solid.box",dict(length=8,width=8,height=2,corner=[-4,-4,0],body_name=body),save=base)
    cad(cli,"appearance.assign",dict(bodies=[body],color="#4d8eb4",opacity=1,
        pbr=dict(metallic=0,roughness=.50,dielectric_ior=1.46)),opened=base,save=plastic)
    for name,pitch,axis in [("pla_x",.2,[1,0,0]),("pla_y",.2,[0,1,0]),("pla_double",.4,[1,0,0])]:
        payload=out/(name+"-source")
        payload.mkdir()
        args=authored(Layer(pitch,.024),[1,-2,2],axis,[0,0,1],0,body,name,payload)
        target=out/(name+".sc")
        initial=cad(cli,"render.surface.import",args["cad_params"],opened=plastic,save=target)
        if not initial["self_contained"]:
            raise ValueError(f"{name}: expected an embedded map")
        (payload/"fdm-sidewall-normal.png").rename(payload/"archived-source.png")
        saved=cad(cli,"render.settings.get",{"name":name},opened=target)
        if initial["setup"]["surfaces"]!=saved["setup"]["surfaces"]:
            raise ValueError(f"{name}: reopened setup differs")

if __name__=="__main__":
    cli=argparse.ArgumentParser(description=__doc__)
    cli.add_argument("new_output",type=Path)
    cli.add_argument("--solidcraft-cli",default="solidcraft-cli")
    a=cli.parse_args()
    prepare(a.solidcraft_cli,a.new_output.resolve())
