"""Render-result card composed only from native, verified PNGs."""
import json
from pathlib import Path
import sys
from PIL import Image,ImageDraw,ImageFont
src,out=map(Path,sys.argv[1:3])
report=json.loads((src/"verified-glass.json").read_text())
assert report["native_clear_and_tinted_verified"] and report["max_abs_error"] < .003
im=Image.new("RGB",(764,410),"#111923");d=ImageDraw.Draw(im)
font=lambda s,b=False:ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans"+("-Bold" if b else "")+".ttf",s)
d.text((24,19),"Penumbra Render  /  Vidrio liso",fill="#f3f5fa",font=font(29,True))
d.text((24,62),"Mismo sólido CAD, cámara y luces. Solo cambia la absorción.",fill="#b9ccdf",font=font(15))
for j,(key,label) in enumerate((("glass-clear","Transparente"),("glass-tinted","Tintado · absorción por milímetro"))):
    x=24+j*365
    tile=Image.open(src/f"{key}.png").convert("RGB")
    assert tile.size==(256,192)
    im.paste(tile.resize((350,263),Image.Resampling.BICUBIC),(x,90))
    d.text((x,366),label,fill="#ecf1f8",font=font(17,True))
d.text((24,391),"Render experimental de SolidCraft · Vulkan por software",fill="#b9ccdf",font=font(13))
im.save(out,optimize=True)
