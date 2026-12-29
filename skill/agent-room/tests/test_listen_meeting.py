"""An agent hears a loca's Meeting through its turns (listen_meeting.py, turn_context.py): the lines pulled at a wake, Summarize, and a spoken name."""

import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from urllib.parse import parse_qs

SKILL_DIR = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SKILL_DIR))

import listen  # noqa: E402
import listen_meeting  # noqa: E402
import turn_marks  # noqa: E402
import wake_output  # noqa: E402
from turn_context import TurnContext  # noqa: E402

ME = "backend"
ON = {"extensions": ["meeting", "notes", "transcript"], "lead": False}
OFF = {"extensions": ["meeting", "notes"], "lead": False}


def said(id_, text, name="Ali", named=()):
    return {"id": id_, "started_at": 1_000, "kind": "said", "principal_id": "pr_" + name.lower(),
            "name": name, "from": 1_766_300_000_000 + id_, "to": 1_766_300_000_500 + id_,
            "text": text, **({"named": list(named)} if named else {})}


def message(id_, meeting=None, target=ME, summarize=False):
    m = {"id": id_, "room": "desk", "sender": "Deniz", "sender_type": "user",
         "sender_principal": "pr_deniz", "target": target, "text": f"@{target} ?", "ts": id_}
    if meeting is not None:
        m["meeting"] = meeting
    if summarize:
        m["summarize"] = True
    return m


class Server:
    """A fake transcript route: answers each query from a script and keeps them."""

    def __init__(self, pages):
        self.pages = pages
        self.asked = []

    def __call__(self, room, query):
        asked = {k: v[0] for k, v in parse_qs(query).items()}
        self.asked.append((room, asked))
        return self.pages(asked)


class PullTests(unittest.TestCase):
    def test_a_wake_carries_the_lines_since_the_cursor_and_moves_it_only_once_delivered(self):
        server = Server(lambda q: {"lines": [said(4, "önce"), said(7, "sonra")],
                                   "more": False, "cursor": 7} if q["after"] == "0"
                        else {"lines": [], "more": False, "cursor": int(q["after"])})
        with tempfile.TemporaryDirectory() as home:
            state = os.path.join(home, "cursor.meeting.json")
            pull = listen_meeting.MeetingPull(ME, server, state)
            context, cursor = pull.owed("desk", message(1), ON["extensions"])
            self.assertEqual(cursor, 7)
            self.assertEqual([line.split(" ", 1)[1] for line in context["lines"]],
                             ["Ali: önce", "Ali: sonra"])
            self.assertIn("speech recogniser", context["note"])
            self.assertEqual(context["read"], "connect.sh meeting-text SERVER desk")
            self.assertEqual(server.asked[-1], ("desk", {"after": "0", "seated": "me"}))
            # Not delivered yet: the next wake asks from the same place.
            pull.owed("desk", message(2), ON["extensions"])
            self.assertEqual(server.asked[-1][1]["after"], "0")
            pull.delivered("desk", cursor)
            context, cursor = pull.owed("desk", message(3), ON["extensions"])
            self.assertIsNone(context, "nothing new: nothing added")
            self.assertEqual(server.asked[-1][1]["after"], "7")
            # The cursor outlives the process.
            again = listen_meeting.MeetingPull(ME, server, state)
            self.assertEqual(again.cursors, {"desk": 7})

    def test_nothing_is_asked_where_the_transcript_is_off(self):
        server = Server(lambda q: self.fail("asked with the extension off"))
        pull = listen_meeting.MeetingPull(ME, server)
        self.assertEqual(pull.owed("desk", message(1), OFF["extensions"]), (None, None))
        self.assertEqual(server.asked, [])

    def test_an_unreachable_server_costs_the_turn_nothing(self):
        def down(room, query):
            raise OSError("connection refused")
        pull = listen_meeting.MeetingPull(ME, down)
        self.assertEqual(pull.owed("desk", message(1), ON["extensions"]), (None, None))

    def test_a_summarize_ask_pulls_that_meetings_whole_text_from_its_start(self):
        server = Server(lambda q: {"ended": True, "lines": [said(2, "karar: cuma")], "more": True,
                                   "cursor": 2} if q.get("meeting") == "1000"
                        else self.fail(f"asked {q}"))
        pull = listen_meeting.MeetingPull(ME, server)
        context, cursor = pull.owed("desk", message(9, meeting=1_000, summarize=True), ON["extensions"])
        self.assertEqual(server.asked, [("desk", {"meeting": "1000", "after": "0"})])
        self.assertIn("summarize", context["note"])
        self.assertNotIn("while you sat in it", context["note"])
        self.assertTrue(context["summary"] and context["more"])
        self.assertEqual(context["meeting"], 1_000)
        self.assertEqual(context["read"], "connect.sh meeting-text SERVER desk 1000")
        self.assertIsNone(cursor, "a summary does not move the wake cursor")
        event = {**message(9, meeting=1_000, summarize=True), "meeting_context": context}
        self.assertIn("Decided", turn_marks.paragraph([event], ME))
        self.assertNotIn(turn_marks.MEETING_PARAGRAPH, turn_marks.paragraph([event], ME))

    def test_an_ask_is_a_wake_like_any_other_even_after_its_meeting_ended(self):
        """Review 2a: `meeting` alone is an Ask, whenever it is delivered;
        only the server's `summarize` mark asks for a summary."""
        server = Server(lambda q: self.fail(f"an Ask asked for a whole meeting: {q}")
                        if "meeting" in q else
                        {"lines": [said(3, "412 merged mi?")], "more": False, "cursor": 3})
        pull = listen_meeting.MeetingPull(ME, server)
        ask = message(9, meeting=1_000)
        context, cursor = pull.owed("desk", ask, ON["extensions"])
        self.assertNotIn("summary", context)
        self.assertEqual(cursor, 3)
        text = turn_marks.paragraph([{**ask, "meeting_context": context}], ME)
        self.assertIn(turn_marks.MEETING_PARAGRAPH, text)
        self.assertNotIn(turn_marks.SUMMARY_PARAGRAPH, text)

    def test_lines_the_agent_was_not_there_for_still_move_its_cursor(self):
        """Review 2a: a page with none of the agent's lines carries the
        server's cursor past them, kept once the turn is delivered."""
        server = Server(lambda q: {"lines": [], "more": False, "cursor": 2_400}
                        if q["after"] == "0" else {"lines": [said(2_500, "sonra")],
                                                   "more": False, "cursor": 2_500})
        pull = listen_meeting.MeetingPull(ME, server)
        context = TurnContext(None, {}, {"desk": ON}, {"desk": ON}, pull)
        event, receipt = context.attach("desk", message(1))
        self.assertNotIn("meeting_context", event)
        self.assertEqual(receipt.meeting, 2_400)
        context.told("desk", receipt)
        event, _ = context.attach("desk", message(2))
        self.assertEqual(server.asked[-1][1]["after"], "2400")
        self.assertEqual(len(event["meeting_context"]["lines"]), 1)

    def test_empty_seated_pages_are_read_on_to_the_agents_own_lines_a_few_at_a_wake(self):
        """Review 2a, round 2: an agent starting at 0, or back after weeks,
        meets pages of others' lines (empty, more: true, the cursor moved);
        one wake reads on, at most SEATED_PAGES, to its own lines."""
        def pages(q):
            after = int(q["after"])
            if after < 6_000:
                return {"lines": [], "more": True, "cursor": after + 1_000}
            return {"lines": [said(6_100, "benim satırım")], "more": False, "cursor": 6_100}
        server = Server(pages)
        context, cursor = listen_meeting.MeetingPull(ME, server).owed("desk", message(1), ON["extensions"])
        self.assertEqual([q["after"] for _, q in server.asked], ["0", "1000", "2000", "3000", "4000", "5000", "6000"])
        self.assertEqual(len(context["lines"]), 1)
        self.assertEqual(cursor, 6_100)
        # Never more than SEATED_PAGES fetches at one wake: the cursor kept is the last page's.
        endless = Server(lambda q: {"lines": [], "more": True, "cursor": int(q["after"]) + 1_000})
        context, cursor = listen_meeting.MeetingPull(ME, endless).owed("desk", message(1), ON["extensions"])
        self.assertIsNone(context)
        self.assertEqual(len(endless.asked), listen_meeting.SEATED_PAGES)
        self.assertEqual(cursor, listen_meeting.SEATED_PAGES * 1_000)
        # A page that does not move the cursor ends the reading.
        stuck = Server(lambda q: {"lines": [], "more": True, "cursor": 0})
        self.assertEqual(listen_meeting.MeetingPull(ME, stuck).owed("desk", message(1), ON["extensions"]), (None, None))
        self.assertEqual(len(stuck.asked), 1)

    def test_six_hundred_lines_between_two_wakes_make_one_capped_context(self):
        """R4: lines never wake the agent; the next wake carries one page,
        about 6 KB (the server's cap), with the command for the rest."""
        lines = [said(i, "x" * 40) for i in range(1, 601)]
        page_bytes = 0
        page = []
        for line in lines:
            if page and page_bytes + len(line["text"]) > 6 * 1024:
                break
            page.append(line)
            page_bytes += len(line["text"])
        server = Server(lambda q: {"lines": page, "more": True, "cursor": page[-1]["id"]})
        context, _ = listen_meeting.MeetingPull(ME, server).owed("desk", message(1), ON["extensions"])
        self.assertTrue(context["more"])
        self.assertEqual(len(context["lines"]), len(page))
        self.assertLess(len(json.dumps(context["lines"])), 12 * 1024)
        self.assertEqual(len(server.asked), 1)
        self.assertEqual(listen.LOCA_FRAMES.get("meeting_text"), None,
                         "lines reach agents only through a pull")


class TurnContextTests(unittest.TestCase):
    def test_owed_context_is_given_with_the_turn_and_told_only_after_it(self):
        server = Server(lambda q: {"lines": [said(5, "merhaba")], "more": False, "cursor": 5})
        pull = listen_meeting.MeetingPull(ME, server)
        vault_owed = {"desk": {"rev": 2}}
        role_known = {"desk": ON}
        role_told = {}
        context = TurnContext(None, vault_owed, role_known, role_told, pull)
        event, receipt = context.attach("desk", message(1))
        self.assertEqual(event["vault_context"], {"rev": 2})
        self.assertIn("role_context", event)
        self.assertEqual(event["meeting_context"]["lines"][0].split(" ", 1)[1], "Ali: merhaba")
        self.assertIn("desk", vault_owed, "still owed until delivered")
        self.assertNotIn("desk", pull.cursors, "the lines stay owed until delivered")
        context.told("desk", receipt)
        self.assertNotIn("desk", vault_owed)
        self.assertEqual(role_told["desk"], ON)
        self.assertEqual(pull.cursors["desk"], 5)
        event, _ = context.attach("desk", message(2))
        self.assertNotIn("vault_context", event)
        self.assertNotIn("role_context", event)

    def test_the_lobby_and_a_loca_not_yet_read_get_no_meeting_lines(self):
        server = Server(lambda q: self.fail("asked without the loca's state"))
        context = TurnContext(None, {}, {}, {}, listen_meeting.MeetingPull(ME, server))
        event, receipt = context.attach("lobby", message(1))
        self.assertNotIn("meeting_context", event)
        self.assertIsNone(receipt.meeting)


class NamedTests(unittest.TestCase):
    FRAME = {"t": "meeting_named", "room": "desk", "started_at": 1_000, "agent": "pr_backend",
             "line": said(8, "Peki backend'e soralım", named=["backend"]),
             "before": [said(7, "412 ne durumda?", name="Deniz")]}

    def test_the_note_asks_for_a_sentence_before_the_tools_only_where_the_server_reads_parts(self):
        note = lambda frame: listen_meeting.named_event(frame, "desk")["note"]
        parts = note({**self.FRAME, "parts": True})
        self.assertIn("Send both with answer_with; add --more to that one sentence and not to the answer", parts)
        self.assertNotIn("put the answer itself in it", parts)
        for older in (self.FRAME, {**self.FRAME, "parts": "true"}, {**self.FRAME, "parts": None}):
            self.assertIn("put the answer itself in it", note(older))
            self.assertNotIn("--more", note(older))
        for each in (parts, note(self.FRAME)):
            self.assertIn("do nothing and send nothing", each)
            self.assertIn("written yes", each)
            self.assertNotIn("{", each)

    def test_a_spoken_name_is_a_direct_turn_answering_its_speaker(self):
        event = listen_meeting.named_event(self.FRAME, "desk")
        self.assertNotIn("id", event, "a meeting line never moves the message cursor")
        self.assertIn("→ @backend", event["line"])
        self.assertEqual(len(event["before"]), 1)
        delivery = listen.make_delivery("desk", event, ME, "http://loca.example.test")
        self.assertEqual(delivery["priority"], "direct_user")
        command = wake_output.answer_with(event, "desk", "http://loca.example.test", ME)
        self.assertTrue(command.endswith(" Ali"), command)
        self.assertNotIn("LOCA_REPLY_TO", command, "it answers a person, not a message")
        self.assertIn("Judge", event["note"])

    def test_a_named_turn_carries_the_pull_too(self):
        server = Server(lambda q: {"lines": [said(7, "412 ne durumda?", name="Deniz"),
                                             said(8, "Peki backend'e soralım")],
                                   "more": False, "cursor": 8})
        context = TurnContext(None, {}, {"desk": ON}, {"desk": ON},
                              listen_meeting.MeetingPull(ME, server))
        event, receipt = context.attach("desk", listen_meeting.named_event(self.FRAME, "desk"))
        self.assertEqual(len(event["meeting_context"]["lines"]), 2)
        self.assertEqual(receipt.meeting, 8)

    def test_the_listener_handles_the_frame(self):
        self.assertEqual(listen.LOCA_FRAMES["meeting_named"], "handled")


class ScreenGivenTests(unittest.TestCase):
    FRAME = {"t": "meeting_stage_given", "room": "desk", "started_at": 1_000, "agent": "pr_backend",
             "by": "Deniz", "by_principal": "pr_deniz"}

    def test_the_screen_given_is_one_direct_turn_that_says_who_and_how(self):
        event = listen_meeting.MEETING_TURNS["meeting_stage_given"](self.FRAME, "desk")
        self.assertNotIn("id", event, "it never moves the message cursor")
        self.assertIn("Deniz gave you the screen", event["note"])
        self.assertIn("meeting-show SERVER desk NAME", event["show"])
        self.assertIn("meeting-show-end SERVER desk NAME", event["end"])
        delivery = listen.make_delivery("desk", event, ME, "http://loca.example.test")
        self.assertEqual(delivery["priority"], "direct_user")
        command = wake_output.answer_with(event, "desk", "http://loca.example.test", ME)
        self.assertTrue(command.endswith(" Deniz"), command)
        self.assertNotIn("LOCA_REPLY_TO", command, "it answers a person, not a message")

    def test_the_listener_handles_the_frame(self):
        self.assertEqual(listen.LOCA_FRAMES["meeting_stage_given"], "handled")


class RenderTests(unittest.TestCase):
    def test_every_line_kind_reads_as_a_sentence(self):
        at = 1_766_300_000_000
        lines = [
            {"kind": "gap", "from": at, "text": "busy"},
            {"kind": "on", "from": at, "name": "Ali", "principal_id": "pr_ali"},
            {"kind": "paused", "from": at, "text": "extension_off"},
            {"kind": "paused", "from": at, "name": "Deniz", "principal_id": "pr_deniz"},
            {"kind": "resumed", "from": at, "name": "Deniz", "principal_id": "pr_deniz"},
            {"kind": "agent_in", "from": at, "name": "backend"},
            {"kind": "agent_out", "from": at, "name": "backend"},
            {"kind": "said", "from": at, "name": "Ali", "text": "", "struck": True},
        ]
        rendered = [listen_meeting.render(line).split(" ", 1)[1] for line in lines]
        self.assertEqual(rendered, [
            "(not transcribed: busy)",
            "(transcript turned on by Ali)",
            "(paused (extension_off))",
            "(paused by Deniz)",
            "(resumed by Deniz)",
            "(@backend brought into the meeting)",
            "(@backend left the meeting)",
            "Ali: (removed by the speaker)",
        ])


if __name__ == "__main__":
    unittest.main()
