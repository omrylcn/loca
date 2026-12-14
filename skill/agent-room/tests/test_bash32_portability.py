"""The kit's shell scripts run on bash 3.2, the bash macOS ships.

``connect.sh status`` and ``doctor`` used ``mapfile``, which bash 3.2 lacks,
and died there on every Mac. No bash 3.2 binary is in the CI image, so this
check reads the scripts for the bash-4-only features that break on 3.2.
"""

import re
import unittest
from pathlib import Path

SKILL_DIR = Path(__file__).resolve().parents[1]

BASH4_ONLY = {
    "mapfile/readarray": re.compile(r"(^|[;&|({]\s*|\s)(mapfile|readarray)\s"),
    "associative array": re.compile(r"\b(declare|local|typeset)\s+-[a-zA-Z]*A"),
    "nameref": re.compile(r"\b(declare|local|typeset)\s+-[a-zA-Z]*n\b"),
    "case conversion": re.compile(r"\$\{[A-Za-z_][A-Za-z0-9_]*(\[[^]]*\])?(\^|,)"),
    "|& pipe": re.compile(r"\|&"),
    ";& / ;;& case fallthrough": re.compile(r";;?&"),
    "negative array index": re.compile(r"\$\{[A-Za-z_][A-Za-z0-9_]*\[-[0-9]"),
    # Under set -u, bash 3.2 calls an empty array unbound: expand it as
    # ${a[@]+"${a[@]}"} (or "${a[*]-}"), never bare.
    "bare array expansion": re.compile(r'(?<![+\w])"\$\{[A-Za-z_][A-Za-z0-9_]*\[[@*]\]\}"'),
}


def kit_scripts():
    return sorted(
        path for path in SKILL_DIR.rglob("*.sh")
        if "tests" not in path.relative_to(SKILL_DIR).parts
    )


class Bash32PortabilityTest(unittest.TestCase):
    def test_kit_scripts_use_no_bash4_only_feature(self):
        scripts = kit_scripts()
        self.assertTrue(any(p.name == "connect.sh" for p in scripts))
        found = []
        for path in scripts:
            for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
                if line.lstrip().startswith("#"):
                    continue
                for feature, pattern in BASH4_ONLY.items():
                    if pattern.search(line):
                        found.append(f"{path.relative_to(SKILL_DIR)}:{number}: {feature}")
        self.assertEqual(found, [], "bash 3.2 (macOS) cannot run these")


if __name__ == "__main__":
    unittest.main()
