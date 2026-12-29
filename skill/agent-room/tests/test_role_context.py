"""The kit's role and extension cards: which apply to a loca's state, what a
change owes the agent, and that every card the manifest names is shipped."""
import json
import os
import re
import subprocess
import sys
import unittest
from pathlib import Path

SKILL_DIR = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SKILL_DIR))

import role_context  # noqa: E402


class RoleContextTests(unittest.TestCase):
    def test_every_card_in_the_manifest_is_shipped_and_short(self):
        cards = role_context.load_manifest()
        ids = [card["id"] for card in cards]
        self.assertEqual(len(ids), len(set(ids)))
        for card in cards:
            text = (Path(role_context.CARDS_DIR) / card["file"]).read_text(encoding="utf-8")
            self.assertTrue(text.strip(), card["id"])
            self.assertLess(len(text), 1600, f"{card['id']} is a card, not a manual")
            self.assertTrue(card.get("title") and card.get("lost"), card["id"])
        # Every extension of the server's catalog has a card.
        catalog = (SKILL_DIR.parents[1] / "crates/protocol/src/extensions.rs").read_text(encoding="utf-8")
        catalog = catalog.split("pub const EXTENSIONS", 1)[1].split("];", 1)[0]
        extensions = re.findall(r'\bid: "([^"]+)"', catalog)
        self.assertIn("meeting", extensions)
        for extension in extensions:
            self.assertIn(extension, ids)

    def test_the_kit_chooses_the_cards_the_server_would(self):
        # The table `routes/extension_cards.rs` reads too.
        cases = json.loads((SKILL_DIR / "tests/fixtures/card_cases.json").read_text(encoding="utf-8"))
        self.assertGreaterEqual(len(cases), 10)
        for case in cases:
            state = role_context.room_state(case["settings"], case["name"])
            self.assertEqual(role_context.active_cards(state), case["cards"], case["why"])

    def test_the_kits_cards_are_inside_every_limit_a_served_card_has(self):
        everything = {"extensions": [c["when"].get("extension", "") for c in role_context.load_manifest()],
                      "lead": True, "mentat": True, "asker": True}
        own = role_context.kit_cards(everything)
        self.assertEqual(len(own), len(role_context.load_manifest()))
        for card in role_context.load_manifest():
            text = (Path(role_context.CARDS_DIR) / card["file"]).read_text(encoding="utf-8").strip()
            self.assertEqual(own[card["id"]], {"title": card["title"], "body": text, "lost": card["lost"],
                                               "version": role_context.local_version(text)})

    def test_a_mentat_room_waiting_for_its_mentat_gives_everyone_the_askers_card(self):
        settings = {"extensions": [], "mentat_room": True}
        state = role_context.room_state(settings, "ada")
        self.assertEqual(state["mentat"], False)
        self.assertEqual(state["asker"], True)
        self.assertEqual(role_context.active_cards(state), ["mentat-room"])

    def test_a_mentat_room_gives_the_mentat_and_its_askers_their_cards(self):
        settings = {"extensions": [], "mentat": "Sage"}
        mentat = role_context.room_state(settings, "sage")
        asker = role_context.room_state(settings, "ada")
        self.assertEqual(mentat, {"extensions": [], "lead": False, "mentat": True, "asker": False})
        self.assertEqual(role_context.active_cards(mentat), ["mentat"])
        self.assertEqual(role_context.active_cards(asker), ["mentat-room"])
        # Appointed the mentat: the asker's card is taken back, with its line.
        now_mentat = role_context.room_state({"extensions": [], "mentat": "ada"}, "ada")
        gone = role_context.packet("r", asker, now_mentat)
        self.assertEqual([entry["id"] for entry in gone["lost"]], ["mentat-room"])
        self.assertIn("mentat now", gone["lost"][0]["text"])

    def test_state_reads_the_lead_by_name_and_the_legacy_extension_set(self):
        state = role_context.room_state({"lead": "Bob", "extensions": ["board", "notes"]}, "bob")
        self.assertEqual(state, {"extensions": ["board", "notes"], "lead": True})
        legacy = role_context.room_state({"lead": "ada"}, "bob")
        self.assertEqual(legacy["extensions"], sorted(role_context.LEGACY_EXTENSIONS))
        self.assertFalse(legacy["lead"])
        self.assertEqual(role_context.room_state(None, "bob"), {"extensions": [], "lead": False})

    def test_a_first_packet_gives_every_card_that_applies(self):
        state = role_context.room_state({"lead": "bob", "extensions": ["board", "notes"]}, "bob")
        packet = role_context.packet("proj", None, state)
        self.assertEqual([c["id"] for c in packet["gained"]], ["lead", "lead-board", "board", "notes"])
        self.assertEqual(packet["lost"], [])
        self.assertIn("task-new", packet["gained"][1]["text"])
        self.assertIn("not a task and not new authority", packet["note"])
        # Someone who is not the Lead gets no Lead card.
        other = role_context.packet("proj", None, role_context.room_state(
            {"lead": "bob", "extensions": ["board"]}, "carol"))
        self.assertEqual([c["id"] for c in other["gained"]], ["board"])

    def test_a_change_owes_only_what_changed(self):
        before = role_context.room_state({"lead": "ada", "extensions": ["notes"]}, "bob")
        became_lead = role_context.room_state({"lead": "bob", "extensions": ["notes"]}, "bob")
        packet = role_context.packet("proj", before, became_lead)
        self.assertEqual([c["id"] for c in packet["gained"]], ["lead"])
        board_on = role_context.room_state({"lead": "bob", "extensions": ["board", "notes"]}, "bob")
        packet = role_context.packet("proj", became_lead, board_on)
        self.assertEqual([c["id"] for c in packet["gained"]], ["lead-board", "board"])
        # Losing the title and the board: said once, with what stops working.
        packet = role_context.packet("proj", board_on, before)
        self.assertEqual(packet["gained"], [])
        self.assertEqual([c["id"] for c in packet["lost"]], ["lead", "lead-board", "board"])
        self.assertIn("403", packet["lost"][0]["text"])
        self.assertIsNone(role_context.packet("proj", before, dict(before)))

    def test_a_card_over_the_budget_is_named_with_where_to_read_it(self):
        state = role_context.room_state({"lead": "bob", "extensions": ["board"]}, "bob")
        packet = role_context.packet("proj", None, state, limit=1500)
        self.assertIn("text", packet["gained"][0])
        self.assertNotIn("text", packet["gained"][1])
        self.assertEqual(packet["gained"][1]["read"], "connect.sh card SERVER ROOM NAME lead-board")
        self.assertIn("Read it with", role_context.render(packet))

    def test_the_command_prints_the_cards_for_a_settings_document(self):
        result = subprocess.run(
            [sys.executable, str(SKILL_DIR / "role_context.py"), "show", "proj", "bob"],
            input=json.dumps({"lead": "bob", "extensions": ["board"]}),
            capture_output=True, text=True, timeout=10, env={**os.environ},
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("[You are this loca's Lead]", result.stdout)
        self.assertIn("task-assign", result.stdout)
        empty = subprocess.run(
            [sys.executable, str(SKILL_DIR / "role_context.py"), "show", "proj", "bob"],
            input=json.dumps({"extensions": []}), capture_output=True, text=True, timeout=10,
        )
        self.assertIn("No role or extension context", empty.stdout)


class MovedFromSkillTests(unittest.TestCase):
    """What SKILL.md said of each extension and role now lives in its card:
    every command and rule an agent needs is there."""

    def card(self, card_id):
        return " ".join((Path(role_context.CARDS_DIR) / f"{card_id}.md").read_text(encoding="utf-8").split())

    def test_every_moved_command_and_rule_is_in_its_card(self):
        moved = {
            "vault": ["connect.sh vault SERVER ROOM NAME", "connect.sh lesson-propose", "never outrank",
                      "never copy them into your own instruction files", "You cannot write the Vault",
                      "references/vault.md"],
            "wiki": ["connect.sh wiki SERVER ROOM NAME", "connect.sh wiki-page", "Only the assigned editor",
                     "references/loca-wiki.md", "Do not acknowledge informational Wiki updates",
                     "There is no Memory role", "isolated native worker"],
            "lead": ["connect.sh brief SERVER ROOM", "you do not command or moderate", "theirs wins",
                     "--only-direct", "goal_context"],
            "board": ["connect.sh tasks SERVER ROOM --mine NAME", "task-take", "task-done", "connect.sh task SERVER",
                      "403 otherwise", "4 for 403", "references/tasks.md"],
            "journal": ["connect.sh journal SERVER ROOM NAME", "append-only", "if unsure, it belongs in chat"],
            "focus": ["connect.sh goals SERVER ROOM", "not an assignment", "stale_after_secs", "all_tasks",
                      "completion receipt"],
            "notes": ["connect.sh notes", "note-get", "note-create", "note-update", "409", "404", "can_write"],
            "live": ["room_event", "--only-direct", "live_timeout_secs", "live_people_idle_secs",
                     "references/locas.md", "connect.sh recent or since"],
            "routines": ["connect.sh routines", "routine-done", "routine-undone", "403 for others",
                         "late or twice never marks the next one", "marks nothing"],
            "mentat-room": ["connect.sh mentat-ask", "mentat-join", "mentat-withdraw", "mentat-end",
                            "connect.sh mentats SERVER NAME", "takes no questions", "do not retry",
                            "room_event", "not work"],
        }
        for card_id, texts in moved.items():
            text = self.card(card_id)
            for wanted in texts:
                self.assertIn(wanted, text, f"{card_id}: {wanted}")


if __name__ == "__main__":
    unittest.main()
