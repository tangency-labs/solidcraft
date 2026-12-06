#!/usr/bin/env python3
"""Build a retained-receiver witness config using the captured shot's lights."""
import argparse
import hashlib
import json
from pathlib import Path


def build(capture, receiver_config):
    try:
        setup = capture["saved_shot"]["resolved_setup_json"]
        if isinstance(setup, str):
            setup = json.loads(setup)
        lighting = setup["job"]["options"]["lighting"]
        finite, delta, environment = (lighting[key] for key in
                                      ("area_lights", "punctual_lights", "environment"))
    except (TypeError, KeyError) as error:
        raise ValueError("missing resolved saved-shot lighting") from error
    if lighting.get("sun") is not None:
        raise ValueError("directional light is not supported by this witness")
    if (not isinstance(finite, list) or not finite or
            not isinstance(delta, list) or not 1 <= len(delta) <= 8 or
            len(finite) + len(delta) > 16 or
            not isinstance(environment, list) or len(environment) != 3):
        raise ValueError("expected bounded rectangular and point/spot lights with RGB environment")
    # Replace the complete light declarations, not just the intensities or
    # position fields. Ignore obsolete light declarations in the receiver file.
    return dict(receiver_config, area_lights=finite, light=delta[0],
                extra_punctual_lights=delta[1:], environment=environment)


def verify_archive(capture, path):
    with path.open("rb") as stream:
        actual = hashlib.file_digest(stream, "sha256").hexdigest()
    if capture.get("archive_sha256") != actual:
        raise ValueError("lighting capture does not match the selected design archive")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture", type=Path)
    parser.add_argument("receiver", type=Path)
    parser.add_argument("--archive", type=Path, help="verify the capture came from this design")
    args = parser.parse_args()
    try:
        capture = json.loads(args.capture.read_text())
        if args.archive is not None:
            verify_archive(capture, args.archive)
        result = build(capture, json.loads(args.receiver.read_text()))
        encoded = json.dumps(result, separators=(",", ":"), allow_nan=False)
        if len(encoded.encode("utf-8")) + 1 > 4096:
            raise ValueError("retained witness configuration exceeds 4096 bytes")
    except (OSError, ValueError, TypeError) as error:
        parser.error(str(error))
    print(encoded)


if __name__ == "__main__":
    main()
