"""Fill the bundle's build-time plugin document declarations, without runtime registration."""
import pathlib
import re
import sys

claims = pathlib.Path(sys.argv[1]).read_text().splitlines()
extensions = sorted({line.strip() for line in claims if line.strip() and not line.startswith("#")})
if any(re.fullmatch(r"[a-z0-9_-]{1,16}", extension) is None for extension in extensions):
    raise SystemExit("invalid plugin importer extension")
types = "".join("<string>" + extension + "</string>" for extension in extensions)
declaration = (
    "<dict><key>CFBundleTypeName</key><string>Plugin CAD files</string>"
    "<key>CFBundleTypeExtensions</key><array>" + types + "</array>"
    "<key>CFBundleTypeRole</key><string>Viewer</string>"
    "<key>LSHandlerRank</key><string>Alternate</string></dict>"
)
plist = pathlib.Path(sys.argv[2])
plist.write_text(plist.read_text().replace("@PLUGIN_DOCUMENT_TYPES@", declaration))
