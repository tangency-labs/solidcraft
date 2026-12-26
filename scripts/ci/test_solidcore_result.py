#!/usr/bin/env python3
"""Self-test for the result check in ci.yml's "SolidCore checks (tests)" job: python3 -I scripts/ci/test_solidcore_result.py

`ci` reads SolidCore's test build and shards only through that job, so it must fail whenever one of them did not pass.
Runs the step's own lines, as GitHub does (`bash -e -o pipefail`), for every combination of results.
"""
import itertools
import os
import re
import subprocess
import textwrap
import unittest

CI = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", ".github", "workflows", "ci.yml")
RESULTS = ("success", "failure", "cancelled", "skipped")


def result_check():
    """The script of the job's first step."""
    with open(CI, encoding="utf-8") as f:
        job = re.search(r"^  solidcore-tests:\n(.*?)(?=^  [\w-]+:\n|\Z)", f.read(), re.S | re.M)[1]
    return textwrap.dedent(re.search(r"^        run: \|\n((?: {10}.*\n|\n)+)", job, re.M)[1])


class SolidcoreResult(unittest.TestCase):
    def test_only_a_passing_build_and_passing_shards_pass(self):
        script = result_check()
        self.assertIn("$BUILD", script)
        for event in ("pull_request", "push", "merge_group", "schedule"):
            # A pull request leaves the doctests and the solids report to its batch.
            extras_due = "skipped" if event == "pull_request" else "success"
            for build, shards, extras in itertools.product(RESULTS, repeat=3):
                env = {"PATH": os.environ["PATH"], "GITHUB_EVENT_NAME": event, "BUILD": build, "SHARDS": shards, "EXTRAS": extras}
                rc = subprocess.run(["bash", "-e", "-o", "pipefail", "-c", script], env=env, capture_output=True).returncode
                due = build == "success" and shards == "success" and extras == extras_due
                self.assertEqual(rc == 0, due, f"{event}: build={build} shards={shards} extras={extras}")


if __name__ == "__main__":
    unittest.main()
