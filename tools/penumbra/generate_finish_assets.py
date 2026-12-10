"""Generate deterministically tileable CAD finish assets for Penumbra."""
from pathlib import Path
import argparse,hashlib,json
import numpy as np
from PIL import Image
from fdm import Layer

def generate(folder,pitch,relief):
    folder.mkdir()
    n=256
    xy=(np.arange(n)+.5)/n
    x,y=np.meshgrid(xy,xy)
    # Periodic growth banding in local U, with long features in V.
    warp=.42*np.sin(2*np.pi*y)+.19*np.sin(4*np.pi*y+2*np.pi*x)
    t=2*np.pi*12*x+warp
    grain=.52+.31*np.sin(t)+.10*np.sin(2*t)+.06*np.sin(2*np.pi*(37*x+2*y))
    grain=np.clip(grain,0,1)
    rgb=np.round(np.array([74,46,27])+(np.array([191,135,83])-np.array([74,46,27]))*grain[:,:,None]).astype("uint8")
    fields={
      "wood_color":rgb,
      "fdm_normal":Layer(pitch,relief).tile(),
    }
    result={}
    for role,arr in fields.items():
        p=folder/f"{role}.png"
        Image.fromarray(arr).save(p)
        result[role]=dict(path=p.name,sha256=hashlib.sha256(p.read_bytes()).hexdigest())
    result["fdm_periods"]=4
    result["fdm_pitch_mm"]=pitch
    (folder/"assets.json").write_text(json.dumps(result,indent=2))
    return result

if __name__=="__main__":
    cli=argparse.ArgumentParser(description=__doc__)
    cli.add_argument("new_asset_folder",type=Path)
    cli.add_argument("--pitch-mm",type=float,default=.2)
    cli.add_argument("--relief-mm",type=float,default=.024)
    a=cli.parse_args()
    print(json.dumps(generate(a.new_asset_folder,a.pitch_mm,a.relief_mm),indent=2))
