"""A turn's marks ask the agent for the right answer (turn_marks.py): spoken, or asked in a Meeting."""

import json
import sys
import unittest
from pathlib import Path

SKILL_DIR = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SKILL_DIR))
sys.path.insert(0, str(Path(__file__).resolve().parent))

import listen_meeting  # noqa: E402
import turn_marks  # noqa: E402
import wake_output  # noqa: E402
from codex_adapter_v2 import attention_prompt  # noqa: E402
from test_claude_wake import NAME, WakeHome, envelope, turn_lines  # noqa: E402


def message(id_, text="what is left", voice=None, meeting=None, target="worker", **marks):
    m = {"id": id_, "room": "bb-pair", "sender": "operator", "sender_type": "user",
         "target": target, "text": text, "ts": id_, **marks}
    if voice is not None:
        m["voice"] = voice
    if meeting is not None:
        m["meeting"] = meeting
    return m


def voice_frame(*args):
    return wake_output.frame(*args, turn_marks.paragraph([message(1, voice=True)], "worker", send=True))


def attention(event):
    return {"attention_id": "attention:1", "room": "bb-pair", "priority": "direct_user",
            "reply_required": 1, "attempts": 0, "event_json": json.dumps(event)}


class SpokenTests(unittest.TestCase):
    def test_a_message_or_a_turn_with_a_spoken_message_is_spoken(self):
        self.assertTrue(turn_marks.spoken(message(1, voice=True)))
        turn = {"t": "turn", "room": "bb-pair", "messages": [message(1), message(2, voice=True)]}
        self.assertTrue(turn_marks.spoken(turn))

    def test_typed_words_and_other_events_are_not(self):
        self.assertFalse(turn_marks.spoken(message(1)))
        self.assertFalse(turn_marks.spoken(message(1, voice=False)))
        # Only the server's own boolean counts, not a word that looks like one.
        self.assertFalse(turn_marks.spoken(message(1, voice="true")))
        self.assertFalse(turn_marks.spoken({"t": "turn", "messages": [message(1)]}))
        self.assertFalse(turn_marks.spoken({"t": "care", "signal": {"id": "x"}}))
        self.assertFalse(turn_marks.spoken(None))


class CodexPromptTests(unittest.TestCase):
    def test_a_spoken_turn_carries_the_paragraph_once(self):
        prompt = attention_prompt("worker", attention(message(1, voice=True)), [])
        self.assertEqual(prompt.count(turn_marks.VOICE_PARAGRAPH), 1)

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
        self.assertIn(turn_marks.VOICE_PARAGRAPH, voice_frame("http://x", "worker", 1, 0))
        # Claude answers with connect.sh send: the sentence before its tools
        # goes with --more, so the person keeps listening.
        self.assertIn(turn_marks.MORE_WITH_SEND, voice_frame("http://x", "worker", 1, 0))
        self.assertNotIn("--more", wake_output.frame("http://x", "worker", 1, 0))

    def test_the_waiter_frames_a_spoken_turn(self):
        home = self.ready_home()
        spoken = envelope("bb-pair", 31, text="what is left")
        spoken["event"]["voice"] = True
        home.append(envelope("bb-pair", 30, text="typed first"), spoken)
        result = home.run_waiter()
        self.assertEqual(result.returncode, 0, result.stderr)
        head, turns = turn_lines(result.stdout)
        self.assertIn(turn_marks.VOICE_PARAGRAPH, head)
        self.assertEqual(turns[1]["event"]["voice"], True)

    def test_the_waiter_says_nothing_of_voice_for_typed_turns(self):
        home = self.ready_home()
        home.append(envelope("bb-pair", 40, text="typed"))
        result = home.run_waiter()
        self.assertEqual(result.returncode, 0, result.stderr)
        head, _ = turn_lines(result.stdout)
        self.assertNotIn("Voice turn", head)


STARTED = 1766300000000


class MeetingTests(unittest.TestCase):
    """The meeting paragraph: only for a marked message to this agent."""

    def test_a_marked_message_to_me_is_asked_in_a_meeting(self):
        self.assertTrue(turn_marks.asked_in_meeting(message(1, meeting=STARTED), "worker"))
        turn = {"t": "turn", "room": "r", "messages": [message(1), message(2, meeting=STARTED)]}
        self.assertTrue(turn_marks.asked_in_meeting(turn, "worker"))

    def test_another_agents_question_or_a_claimed_mark_is_not(self):
        # The same message reaches another agent at the table: not its question.
        self.assertFalse(turn_marks.asked_in_meeting(message(1, meeting=STARTED), "reviewer"))
        self.assertFalse(turn_marks.asked_in_meeting(message(1, meeting=STARTED, target=None), "worker"))
        # Only the server's number counts.
        for claimed in (True, "1766300000000", None):
            self.assertFalse(turn_marks.asked_in_meeting(message(1, meeting=claimed), "worker"), claimed)
        self.assertFalse(turn_marks.asked_in_meeting(message(1), "worker"))

    def test_the_voice_paragraph_is_unchanged_and_the_meeting_one_is_apart(self):
        self.assertEqual(turn_marks.paragraph([message(1, voice=True)], "worker"), turn_marks.VOICE_PARAGRAPH)
        self.assertEqual(turn_marks.paragraph([message(1, meeting=STARTED)], "worker"), turn_marks.MEETING_PARAGRAPH)
        self.assertEqual(turn_marks.paragraph([message(1, meeting=STARTED)], "reviewer"), "")
        self.assertEqual(turn_marks.paragraph([message(1)], "worker", send=True), "")
        both = turn_marks.paragraph([message(1, voice=True), message(2, meeting=STARTED)], "worker", send=True)
        self.assertEqual(both, " ".join([turn_marks.VOICE_PARAGRAPH, turn_marks.MORE_WITH_SEND,
                                         turn_marks.MEETING_PARAGRAPH]))
        # A meeting question is not spoken back: no --more.
        self.assertNotIn("--more", turn_marks.paragraph([message(1, meeting=STARTED)], "worker", send=True))

    def test_the_meeting_text_says_what_the_plan_says(self):
        for words in ("speech recogniser", "at most three short sentences",
                      "not a\nconfirmed order".replace("\n", " "), "written yes"):
            self.assertIn(words, turn_marks.MEETING_PARAGRAPH)

    def test_an_agent_asked_in_a_meeting_knows_its_first_message_is_the_one_read_aloud(self):
        named = listen_meeting.named_event({"t": "meeting_named", "line": {}}, "desk")["note"]
        for text in (turn_marks.MEETING_PARAGRAPH, named):
            self.assertIn("read aloud", text)
            self.assertIn("put the answer itself in it", text)
            # A room-server without the voice reads nothing: the kit promises no listener.
            self.assertNotIn("everyone hears", text)
        self.assertIn("may hear it", turn_marks.MEETING_PARAGRAPH)

    def test_a_server_that_reads_parts_gets_a_sentence_before_the_tools(self):
        ask = message(1, meeting=STARTED, parts=True)
        text = turn_marks.paragraph([ask], "worker", send=True)
        self.assertIn(turn_marks.ANSWER_IN_PARTS, text)
        # Both go out with the command that carries LOCA_REPLY_TO: without it
        # the server finds no question they answer, and reads neither.
        self.assertIn("Send both with the turn's answer_with command (its LOCA_REPLY_TO", text)
        self.assertIn("that one sentence with --more added, the answer without it", text)
        # Not both: the first message is no longer the one that is read.
        self.assertNotIn("put the answer itself in it", text)
        # The rest of the paragraph stands: the recogniser, the written yes.
        for words in ("speech recogniser", "at most three short sentences", "written yes"):
            self.assertIn(words, text)
        # Codex's adapter marks its commentary itself: its model is not told how.
        self.assertIn(turn_marks.ANSWER_IN_PARTS, turn_marks.turn_text(ask, "worker"))
        self.assertNotIn("--more", turn_marks.turn_text(ask, "worker"))

    def test_an_older_server_or_another_agents_question_gets_no_part(self):
        # There the first message uses up the question: a sentence before the
        # tools would lose the answer its voice.
        for parts in ({}, {"parts": False}, {"parts": "true"}, {"parts": 1}):
            text = turn_marks.paragraph([message(1, meeting=STARTED, **parts)], "worker", send=True)
            self.assertEqual(text, turn_marks.MEETING_PARAGRAPH, parts)
        turn = {"t": "turn", "messages": [
            message(1, meeting=STARTED, parts=True, target="reviewer"), message(2, meeting=STARTED)]}
        self.assertEqual(turn_marks.paragraph([turn], "worker", send=True), turn_marks.MEETING_PARAGRAPH)

    def test_codex_carries_it_only_for_its_own_question(self):
        prompt = attention_prompt("worker", attention(message(1, meeting=STARTED)), [])
        self.assertEqual(prompt.count(turn_marks.MEETING_PARAGRAPH), 1)
        other = attention_prompt("reviewer", attention(message(1, meeting=STARTED)), [])
        self.assertNotIn("Meeting ask", other)

    def test_the_waiter_frames_a_meeting_question_for_its_agent(self):
        # envelope() addresses the message to this identity (NAME).
        home = WakeHome(self)
        home.service_up()
        home.lease()
        asked = envelope("team", 51, text="is 412 merged?")
        asked["event"]["meeting"] = STARTED
        home.append(asked)
        result = home.run_waiter()
        self.assertEqual(result.returncode, 0, result.stderr)
        head, turns = turn_lines(result.stdout)
        self.assertEqual(turns[0]["event"]["meeting"], STARTED)
        self.assertIn(turn_marks.MEETING_PARAGRAPH, head)
        self.assertNotIn("Voice turn", head)

    def test_the_waiter_says_nothing_of_a_question_asked_of_another_agent(self):
        home = WakeHome(self)
        home.service_up()
        home.lease()
        asked = envelope("team", 52, text="@reviewer is 412 merged?")
        asked["event"]["meeting"] = STARTED
        asked["event"]["target"] = NAME + "-other"
        home.append(asked)
        result = home.run_waiter()
        self.assertEqual(result.returncode, 0, result.stderr)
        head, _ = turn_lines(result.stdout)
        self.assertNotIn("Meeting ask", head)


if __name__ == "__main__":
    unittest.main()
