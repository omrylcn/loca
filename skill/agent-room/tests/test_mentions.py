"""The kit reads mentions with the server's grammar: docs/mention-cases.json
pins it for both (crates/server/src/hub.rs `mentioned_names`)."""
import json
import sys
import unittest
from pathlib import Path

KIT = Path(__file__).resolve().parents[1]
ROOT = KIT.parents[1]
sys.path.insert(0, str(KIT))

import listen  # noqa: E402
import listen_addressing  # noqa: E402

CASES = json.loads((ROOT / "docs" / "mention-cases.json").read_text(encoding="utf-8"))["cases"]


class MentionGrammarTests(unittest.TestCase):
    def test_the_shared_cases(self):
        for case in CASES:
            with self.subTest(text=case["text"]):
                self.assertEqual(listen_addressing.mentions(case["text"]), case["names"])

    def test_a_dotted_name_is_called(self):
        message = {"text": "@ops.bot review this", "target": None}
        self.assertTrue(listen.directly_names(message, "ops.bot"))
        self.assertTrue(listen.addresses(message, "ops.bot"))
        self.assertFalse(listen.addresses(message, "ops"))
        self.assertFalse(listen.broadcasts(message))

    def test_all_is_everyone_but_all_dot_bot_is_a_name(self):
        self.assertTrue(listen.broadcasts({"text": "@all please look"}))
        self.assertFalse(listen.broadcasts({"text": "@all.bot is a name"}))


class CallRecordTests(unittest.TestCase):
    """The server's line for an audio call nobody answered (kind ``call``)
    reaches an agent only in history it may read. It is never a turn."""

    def test_a_call_line_is_never_a_turn(self):
        line = {
            "id": 7, "room": "bb-pair", "kind": "call", "sender": "ayse",
            "sender_type": "user", "text": "Audio call · not answered",
        }
        # Even shaped as if it named the agent, it calls nobody.
        named = {**line, "target": "bot", "reply_to_sender": "bot", "text": "@bot @all"}
        for message in (line, named):
            with self.subTest(message=message):
                self.assertIsNone(listen_addressing.calls(message, "bot"))
                self.assertIsNone(listen_addressing.hears(message, "bot", "bb-pair", lead=True, mentat=True))
                # Not live delivery, not the Lead's overview, not a REST recovery.
                for only_direct, lead in ((None, False), (None, True), ("bot", False)):
                    self.assertFalse(listen_addressing.should_deliver_message(
                        message, skip_own="bot", only_direct=only_direct, current_lead=lead,
                        room="bb-pair"))
                self.assertNotIn(listen_addressing.delivery_priority(message, "bot", room="bb-pair"),
                                 ("direct_user", "broadcast", "addressed_agent"))


if __name__ == "__main__":
    unittest.main()
