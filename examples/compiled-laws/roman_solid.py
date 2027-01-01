"""Build the two lobes of the bounded Roman surface as one filled solid."""
import argparse
import json
import os
from pathlib import Path
import subprocess

from klein_wall import check_body
from runtime_demo import save, solid


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new directory")
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--generator", type=Path, required=True)
    parser.add_argument("--audit", action="store_true")
    args = parser.parse_args()
    cli = str(args.cli.resolve(strict=True))
    os.environ.update(SOLIDCRAFT_CLI=cli, SOLIDCRAFT_NO_DOWNLOAD="1")
    import solidcraft as sc

    data = json.loads(subprocess.check_output([args.generator.resolve(strict=True)]))
    folder = args.output.resolve()
    folder.mkdir(parents=True)
    save(folder / "Source.json", {k: v for k, v in data.items() if k not in ("nets", "caps")})
    opts = dict(cli=cli, allow_paths=[str(folder)])
    with sc.headless(**opts) as doc:
        sides = []
        for i, net in enumerate(data["nets"]):
            name = f"Lobe{i}" if i < 4 else f"Bridge{i-4}"
            doc.call("surface.from_net", net=net, name="Make"+name, body_name=name)
            sides.append(name)
        joined = doc.call("surface.stitch", bodies=sides, name="JoinLobes")
        print(joined, flush=True)
        skin, = joined["changed_bodies"]
        caps = []
        for i, edges in enumerate(data["caps"]):
            name = f"Cap{i}"
            result = doc.call("surface.patch", edges=edges, body=skin, name="Make"+name, body_name=name)
            print(result, flush=True)
            caps.append(name)
        doc.call("surface.stitch", bodies=[skin, *caps], name="CloseRoman")
        check_body(doc, folder, "Roman")
        solid(sc, opts, folder, doc, "Roman", data["volume_mm3"], args.audit,
              stl_options=dict(quality="fine", curved_faces="chord", flat_faces="compact"))


if __name__ == "__main__":
    main()
