"""scripts/check-changelog.py: a released version's heading and text stay."""

import importlib.util
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[3] / "scripts" / "check-changelog.py"
spec = importlib.util.spec_from_file_location("check_changelog", SCRIPT)
changelog = importlib.util.module_from_spec(spec)
spec.loader.exec_module(changelog)

BASE = "# Changelog\n\n## [Unreleased]\n\n## [1.1.0] - 2026-01-02\n\n- two\n\n## [1.0.0] - 2026-01-01\n\n- one\n"


class ChangelogTests(unittest.TestCase):
    def test_an_entry_under_unreleased_and_a_new_release_pass(self):
        added = BASE.replace("## [Unreleased]\n", "## [Unreleased]\n\n### Fixed\n\n- three\n")
        self.assertEqual(changelog.problems(BASE, added), [])
        released = BASE.replace("## [Unreleased]\n", "## [Unreleased]\n\n## [1.2.0] - 2026-01-03\n\n- three\n")
        self.assertEqual(changelog.problems(BASE, released), [])

    def test_the_link_lines_at_the_end_may_change(self):
        links = "\n[Unreleased]: https://example.test/compare/v1.1.0...HEAD\n[1.1.0]: https://example.test/compare/v1.0.0...v1.1.0\n"
        released = (BASE + links).replace("## [Unreleased]\n", "## [Unreleased]\n\n## [1.2.0] - 2026-01-03\n\n- three\n")
        released = released.replace("v1.1.0...HEAD", "v1.2.0...HEAD\n[1.2.0]: https://example.test/compare/v1.1.0...v1.2.0")
        self.assertEqual(changelog.problems(BASE + links, released), [])

    def test_a_released_heading_replaced_by_new_entries_fails(self):
        lost = BASE.replace("## [1.1.0] - 2026-01-02\n", "### Fixed\n\n- three\n")
        self.assertEqual(changelog.problems(BASE, lost), ["CHANGELOG.md: the heading '## [1.1.0] - 2026-01-02' is gone"])

    def test_released_text_cut_or_changed_fails(self):
        for head in (BASE.replace("- one\n", ""), BASE.replace("- two", "- 2")):
            self.assertIn("text of a released version changed", changelog.problems(BASE, head)[0])

    def test_only_the_newest_version_may_gain_lines(self):
        self.assertEqual(changelog.problems(BASE, BASE.replace("- two\n", "- three\n- two\n- four\n")), [])
        older = BASE.replace("- one\n", "- one\n- three\n")
        self.assertIn("text of a released version changed", changelog.problems(BASE, older)[0])
        swapped = BASE.replace("- two\n", "- three\n- two\n")
        self.assertIn("text of a released version changed", changelog.problems(swapped, BASE.replace("- two\n", "- two\n- three\n"))[0])


if __name__ == "__main__":
    unittest.main()
