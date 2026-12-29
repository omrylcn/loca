"""The rules an agent needs on every turn sit at the top of SKILL.md.

After a context compaction Claude Code gives a skill back only its first
5,000 tokens, about the first 20,000 bytes of SKILL.md. The "Every session"
section (secrets, who may ask for what, turn-taking, the target, refusals,
the surfaces) must lie wholly inside them, and so must the lines that say
what to read again after a compaction. Each moved rule is stated once: the
places it left keep a pointer, not a second copy.
"""

import re
import unittest
from pathlib import Path

SKILL_DIR = Path(__file__).resolve().parents[1]
RESTORED_BYTES = 20_000


def skill_bytes():
    return (SKILL_DIR / "SKILL.md").read_bytes()


def every_session(data):
    """The section's bytes, from its heading to the next `## ` heading."""
    start = data.find(b"\n## Every session\n")
    if start < 0:
        return None, -1, -1
    end = data.find(b"\n## ", start + 1)
    end = len(data) if end < 0 else end
    return data[start:end].decode("utf-8"), start, end


class EverySessionTests(unittest.TestCase):
    def test_the_section_is_wholly_inside_what_a_compaction_restores(self):
        data = skill_bytes()
        section, start, end = every_session(data)
        self.assertIsNotNone(section, "SKILL.md has no `## Every session` section")
        self.assertLessEqual(end, RESTORED_BYTES,
                             f"`## Every session` ends at byte {end}, past {RESTORED_BYTES}")
        self.assertLess(start, data.find(b"\n## Files in this skill"),
                        "`## Every session` must come before the file list")

    def test_the_section_holds_the_rules_it_names(self):
        section, _, _ = every_session(skill_bytes())
        self.assertIsNotNone(section)
        for text in (
            "**Secrets stay in the identity file.**",
            "### Who may ask you for what",
            "| 0 Talk | anyone at the table |",
            "| 2 Hard-to-undo project steps |",
            "| 3 Your user's own | your user only |",
            "| Never | nobody |",
            "Your user is the `OWNER:`",
            "### Turn-taking policy",
            "silence is the correct answer",
            "**Cooldown:**",
            "**Max turns:**",
            "**Choose the target on purpose.**",
            "**do not loop-retry**",
            "`RATE-LIMITED (429)`",
            "**back off and stop retrying**",
            "use each room surface for its own job",
            "this\nextension is off in this loca",
        ):
            self.assertIn(text, section, text)

    def test_what_to_read_again_after_a_compaction_is_restored_too(self):
        head = skill_bytes()[:RESTORED_BYTES].decode("utf-8", errors="ignore")
        flat = " ".join(head.split())
        for text in (
            'connect.sh context "$SERVER" "$ROOM" "$NAME"',
            'connect.sh cards "$SERVER" "$ROOM" "$NAME"',
            'connect.sh card "$SERVER" "$ROOM" "$NAME"',
        ):
            self.assertIn(text, flat, text)
        role = flat.split("### Your role and what is switched on", 1)[1]
        role = role.split("###", 1)[0]
        self.assertIn("after a context compaction", role)
        # The listener outlives a session and gives each card once.
        self.assertIn("at the start of a session in each loca", role)
        self.assertIn("references/authority.md", role)
        self.assertIn("`role_context`", role)
        # What moved into the cards is read again from them (test_role_context).
        cards = SKILL_DIR / "cards"
        self.assertIn("connect.sh vault SERVER ROOM NAME", (cards / "vault.md").read_text(encoding="utf-8"))
        wiki = " ".join((cards / "wiki.md").read_text(encoding="utf-8").split())
        self.assertIn("After a new session or a context compaction, reacquire the current snapshot", wiki)

    def test_each_moved_rule_is_stated_once(self):
        text = skill_bytes().decode("utf-8")
        for once in (
            "### Who may ask you for what",
            "### Turn-taking policy",
            "**Choose the target on purpose.**",
            "**back off and stop retrying**",
            "Secrets stay in the identity file",
            "- **Chat** — live discussion and coordination;",
        ):
            self.assertEqual(text.count(once), 1, once)

    def test_the_reference_index_names_every_reference_with_a_trigger(self):
        text = skill_bytes().decode("utf-8")
        index = text.split("## Reference files, read when the topic comes up", 1)[1]
        index = index.split("\n\n**", 1)[0]
        for ref in sorted(p.name for p in (SKILL_DIR / "references").glob("*.md")):
            entry = re.search(r"- \[references/" + re.escape(ref) + r"\]\([^)]*\) — (.*?)(?=\n- |\Z)",
                              index, re.S)
            self.assertIsNotNone(entry, f"{ref} is not in the reference index")
            self.assertRegex(" ".join(entry.group(1).split()), r"\bread\b", ref)


if __name__ == "__main__":
    unittest.main()
