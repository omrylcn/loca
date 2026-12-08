"""A spoken message asks the agent for a short spoken answer (voice_turn.py)."""

import json
import sys
import unittest
from pathlib import Path

SKILL_DIR = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SKILL_DIR))
sys.path.insert(0, str(Path(__file__).resolve().parent))

import voice_turn  # noqa: E402
import wake_output  # noqa: E402
from codex_adapter_v2 import attention_prompt  # noqa: E402
from test_claude_wake import WakeHome, envelope, turn_lines  # noqa: E402


def message(id_, text="what is left", voice=None):
    m = {"id": id_, "room": "bb-pair", "sender": "operator", "sender_type": "user",
         "target": "worker", "text": text, "ts": id_}
    if voice is not None:
        m["voice"] = voice
    return m


def attention(event):
    return {"attention_id": "attention:1", "room": "bb-pair", "priority": "direct_user",
            "reply_required": 1, "attempts": 0, "event_json": json.dumps(event)}


class SpokenTests(unittest.TestCase):
    def test_a_message_or_a_turn_with_a_spoken_message_is_spoken(self):
        self.assertTrue(voice_turn.spoken(message(1, voice=True)))
        turn = {"t": "turn", "room": "bb-pair", "messages": [message(1), message(2, voice=True)]}
        self.assertTrue(voice_turn.spoken(turn))

    def test_typed_words_and_other_events_are_not(self):
        self.assertFalse(voice_turn.spoken(message(1)))
        self.assertFalse(voice_turn.spoken(message(1, voice=False)))
        # Only the server's own boolean counts, not a word that looks like one.
        self.assertFalse(voice_turn.spoken(message(1, voice="true")))
        self.assertFalse(voice_turn.spoken({"t": "turn", "messages": [message(1)]}))
        self.assertFalse(voice_turn.spoken({"t": "care", "signal": {"id": "x"}}))
        self.assertFalse(voice_turn.spoken(None))


class CodexPromptTests(unittest.TestCase):
    def test_a_spoken_turn_carries_the_paragraph_once(self):
        prompt = attention_prompt("worker", attention(message(1, voice=True)), [])
        self.assertEqual(prompt.count(voice_turn.PARAGRAPH), 1)

    def test_a_typed_turn_carries_nothing(self):
        prompt = attention_prompt("worker", attention(message(1)), [])
        self.assertNotIn("Voice turn", prompt)

    def test_codex_is_not_told_to_mark_more(self):
        # Its adapter marks commentary items with more itself.
        prompt = attention_prompt("worker", attention(message(1, voice=True)), [])
        self.assertNotIn("--more", prompt)


class ClaudeWakeTests(unittest.TestCase):
    def ready_home(self):
        home = WakeHome(self)
        home.service_up()
        home.lease()
        return home

    def test_the_frame_says_it_only_for_a_spoken_turn(self):
        self.assertNotIn("Voice turn", wake_output.frame("http://x", "worker", 1, 0))
        self.assertIn(voice_turn.PARAGRAPH, wake_output.frame("http://x", "worker", 1, 0, True))
        # Claude answers with connect.sh send: the sentence before its tools
        # goes with --more, so the person keeps listening.
        self.assertIn(voice_turn.MORE_WITH_SEND, wake_output.frame("http://x", "worker", 1, 0, True))
        self.assertNotIn("--more", wake_output.frame("http://x", "worker", 1, 0))

    def test_the_waiter_frames_a_spoken_turn(self):
        home = self.ready_home()
        spoken = envelope("bb-pair", 31, text="what is left")
        spoken["event"]["voice"] = True
        home.append(envelope("bb-pair", 30, text="typed first"), spoken)
        result = home.run_waiter()
        self.assertEqual(result.returncode, 0, result.stderr)
        head, turns = turn_lines(result.stdout)
        self.assertIn(voice_turn.PARAGRAPH, head)
        self.assertEqual(turns[1]["event"]["voice"], True)

    def test_the_waiter_says_nothing_of_voice_for_typed_turns(self):
        home = self.ready_home()
        home.append(envelope("bb-pair", 40, text="typed"))
        result = home.run_waiter()
        self.assertEqual(result.returncode, 0, result.stderr)
        head, _ = turn_lines(result.stdout)
        self.assertNotIn("Voice turn", head)


if __name__ == "__main__":
    unittest.main()
