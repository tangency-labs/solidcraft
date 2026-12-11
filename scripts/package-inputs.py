#!/usr/bin/env python3
"""Stage root-owned inputs before cargo package/publish; --clean removes staged files.

Run from any directory. Sources remain canonical; ordinary builds copy them directly
into OUT_DIR. Only publication needs these ignored, explicitly included package files.
"""
import argparse
from pathlib import Path
import shutil
import subprocess


def stage(root, clean=False):
    for inventory in sorted((root / 'crates').glob('*/package-inputs.txt')):
        for relative in inventory.read_text().splitlines():
            source = root / relative
            destination = inventory.parent / 'embedded' / relative
            if clean:
                destination.unlink(missing_ok=True)
            else:
                destination.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(source, destination)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--clean', action='store_true')
    parser.add_argument('command', nargs=argparse.REMAINDER,
                        help='optional cargo package/publish command after --')
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1]
    command = args.command[1:] if args.command[:1] == ['--'] else args.command
    stage(root, args.clean)
    if command:
        try:
            result = subprocess.run(command, cwd=root, check=False)
        finally:
            stage(root, clean=True)
        raise SystemExit(result.returncode)
