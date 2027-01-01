"""Assemble and read back a reproducible archive of a completed showcase run."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import shutil
import tempfile
import zipfile

from check_iges import require
from showcase import CASES, write_json


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def digest(file):
    return sha256(file.read_bytes()).hexdigest()


def package(root, archive):
    files = ["index.html", "Showcase/Showcase.sc", "Showcase/pair.json", "Showcase/pair-reopened.json"]
    title = "# SolidCraft compiled law surfaces"
    lines = [title, "", "Open [the gallery](index.html) for the models, orthographic views and sections.",
             "Use [Showcase.sc](Showcase/Showcase.sc) to open T1 and S1 together.",
             "The .sc files retain the recipes. Kernel queries, STEP AP242 and IGES use the fitted B-splines.",
             "Both print formats use millimetres. STL has no unit metadata.", "",
             "| Case | Faces | CAD volume (mm³) | Reference (mm³) | STL triangles | Worst sampled print distance (mm) |",
             "|---|---:|---:|---:|---:|---:|"]
    rows = {}
    for case in CASES:
        folder = root/case
        recipe = folder/f"{case}.recipe.json"
        shutil.copyfile(folder/"create.json", recipe)
        required = [f"{case}.{ext}" for ext in ("sc", "step", "igs", "3mf", "stl", "iso.png", "top.png",
                                                 "section.png", "metrics.json", "recipe.json")]
        required += ["edit.json", "radial.json", "rejected.json", "created.json", "reopened.json",
                     "edited.json", "undone.json", "redone.json", "restored.json"]
        if case == "S1":
            required.append("harmonic.json")
        files.extend(f"{case}/{name}" for name in required)
        metrics = read(folder/f"{case}.metrics.json")
        radial = read(folder/"radial.json")
        require(set(metrics["fresh_imports"]) == {"igs", "step"}, "missing fresh import")
        for ext in ("stl","3mf"):
            require(radial[ext]["radial_degree"] == 1 and
                    radial[ext]["positive_triangles"] == metrics[ext]["triangles"], (case,ext))
        sample = max(max(radial[ext]["sampled"].values()) for ext in ("3mf", "stl"))
        require(sample <= 0.05, "print tolerance")
        cad = read(folder/"reopened.json")["total"]["volume_mm3"]
        require(abs(cad/metrics["reference_mm3"] - 1) <= 0.001, "volume tolerance")
        rows[case] = dict(volume_mm3=cad, exchange=metrics, print_checks=radial)
        lines.append(f'| [{case}]({case}/{case}.sc) | {metrics["faces"]} | {cad:.5f} | '
                     f'{metrics["reference_mm3"]:.5f} | {metrics["stl"]["triangles"]} | {sample:.6f} |')
    lines.extend(["", "## What was checked", "",
                  "Each design was saved and reopened in another Python session. A parameter edit, undo, redo,",
                  "a rejected invalid edit and restoration were checked by measurement. S1 also changed harmonic.",
                  "The CAD files were reopened in separate SolidCore processes. Their control nets and knots",
                  "were compared with the independently generated fit. Each metrics file records the results.",
                  "The mesh readers checked connectivity, orientation, volume, Euler characteristic, vertex",
                  "links and a one-to-one radial projection for these fixtures. Distances compare matching radial",
                  "positions at vertices, edge midpoints and triangle centroids. They are sampled maxima.",
                  "The tests do not cover arbitrary recipes, third-party readers, slicing or printing.",
                  "The views are software renders of each actual STL, including a section in the XY plane.", ""])
    (root/"REPORT.md").write_text("\n".join(lines), encoding="utf-8")
    files.append("REPORT.md")
    for file in files:
        require((root/file).stat().st_size > 0, file)
    manifest = dict(cases=rows, sha256={file:digest(root/file) for file in files})
    write_json(root/"manifest.json", manifest)
    files.append("manifest.json")
    with zipfile.ZipFile(archive, "x", zipfile.ZIP_DEFLATED) as out:
        for file in files:
            out.write(root/file, file)
    with zipfile.ZipFile(archive) as saved, tempfile.TemporaryDirectory(dir=archive.parent) as dest:
        require(saved.namelist() == files, "archive members")
        saved.extractall(dest)
        for file in files:
            require(digest(root/file) == digest(Path(dest)/file), file)
    print(archive, len(files), digest(archive))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("archive", type=Path)
    args = parser.parse_args()
    package(args.root, args.archive)
