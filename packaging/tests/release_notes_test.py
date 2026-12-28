#!/usr/bin/env python3
"""Offline checks for the release notes generated before creating a draft."""
import json
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import release_notes  # noqa: E402


class ReleaseNotes(unittest.TestCase):
    def test_only_changes_are_sorted_and_never_cross_categories(self):
        intro = "* Windows\n* Linux\n\n## What's Changed\n### Import and export\n"
        first = "* STEP import by @z in https://github.com/org/repo/pull/8\n"
        second = "* step import by @a in https://github.com/org/repo/pull/4\n"
        last = "* Zipped files by @x in https://github.com/org/repo/pull/6\n"
        other = "\n### Other changes\n* A new command by @y in https://github.com/org/repo/pull/1\n"
        tail = "\n## New Contributors\n* @z joined\n* @a joined\n\n**Full Changelog**: link\n"
        original = intro + first + last + second + other + tail
        expected = intro + first + second + last + other + tail
        self.assertEqual(release_notes.sort_changes(original), expected)
        self.assertEqual(release_notes.sort_changes(expected), expected)

    def test_no_categories_or_final_newline(self):
        self.assertEqual(release_notes.sort_changes("## What's Changed\n* Z\n* A"),
                         "## What's Changed\n* A\n* Z")
        self.assertEqual(release_notes.sort_changes("* Z\n* A"), "* Z\n* A")

    def test_first_release_and_previous_prerelease(self):
        for tag in ("", "v1.0.0-nightly"):
            with self.subTest(tag=tag), patch.object(subprocess, "check_output") as gh:
                gh.side_effect = [tag + "\n", json.dumps({"body": "## What's Changed\n* Z\n* A"})]
                self.assertEqual(release_notes.generate("v1.0.0", "org/repo", "abc"),
                                 "## What's Changed\n* A\n* Z")
                listing, generate = [call.args[0] for call in gh.call_args_list]
                self.assertIn("--exclude-drafts", listing)
                self.assertNotIn("--exclude-pre-releases", listing)
                self.assertIn("repos/org/repo/releases/generate-notes", generate)
                self.assertIn("tag_name=v1.0.0", generate)
                self.assertIn("target_commitish=abc", generate)
                previous = [arg for arg in generate if arg.startswith("previous_tag_name=")]
                self.assertEqual(previous, [f"previous_tag_name={tag}"] if tag else [])


if __name__ == "__main__":
    unittest.main()
