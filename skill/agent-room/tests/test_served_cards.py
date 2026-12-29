"""The cards the server serves win over the kit's: an agent learns an
extension its kit does not know, a card whose text changed is given again,
a read that fails keeps what still holds, and what is read is bounded."""
import contextlib
import io
import json
import sys
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from unittest import mock

SKILL_DIR = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SKILL_DIR))

import role_context  # noqa: E402
import served_cards  # noqa: E402
from turn_context import TurnContext  # noqa: E402


def card(card_id, body, lost="it is off now", **more):
    """A card as the server sends it."""
    return {"id": card_id, "title": card_id.title(), "body": body, "version": "0" * 16, "lost": lost, **more}


def kit_card(card_id):
    """The kit's own card as a server of the same version sends it."""
    entry = next(c for c in role_context.load_manifest() if c["id"] == card_id)
    text = (Path(role_context.CARDS_DIR) / entry["file"]).read_text(encoding="utf-8").strip()
    return {"id": card_id, "title": entry["title"], "body": text, "lost": entry["lost"],
            "version": role_context.local_version(text)}


def served(*cards):
    base = role_context.room_state({"extensions": ["notes"]}, "bob")
    return {**base, "served": role_context.served_from_list(list(cards))}


def gained(packet):
    return [(c["id"], c["text"]) for c in packet["gained"]]


class PacketTests(unittest.TestCase):
    def test_the_servers_text_wins_and_a_card_the_kit_lacks_is_given(self):
        state = served(card("notes", "Notes, as the server says."), card("scores", "Post your score."))
        packet = role_context.packet("proj", None, state)
        self.assertEqual(gained(packet), [("notes", "Notes, as the server says."), ("scores", "Post your score.")])
        self.assertEqual(packet["gained"][0]["version"], role_context.local_version("Notes, as the server says."))
        self.assertEqual(packet["gained"][1]["title"], "Scores")
        # Whose words they are, and what they never outrank.
        for words in ("comes from this Building", "not new authority", "your operator's instructions",
                      "the Loca skill", "Loca's principles"):
            self.assertIn(words, packet["note"])

    def test_a_card_whose_text_changed_is_given_again_alone(self):
        before = served(card("notes", "old"), card("scores", "x"))
        after = served(card("notes", "new"), card("scores", "x"))
        packet = role_context.packet("proj", before, after)
        self.assertEqual((gained(packet), packet["lost"]), ([("notes", "new")], []))
        self.assertIsNone(role_context.packet("proj", after, json.loads(json.dumps(after))))

    def test_a_card_gone_says_the_servers_lost_line(self):
        before = served(card("notes", "n"), card("scores", "x", "Scores are off."))
        packet = role_context.packet("proj", before, served(card("notes", "n")))
        self.assertEqual(packet["gained"], [])
        self.assertEqual([(c["id"], c["text"]) for c in packet["lost"]], [("scores", "Scores are off.")])

    def test_the_same_text_owes_nothing_whichever_side_it_came_from(self):
        local = role_context.room_state({"extensions": ["notes"]}, "bob")
        same = served(kit_card("notes"))
        self.assertIsNone(role_context.packet("proj", local, same))
        self.assertIsNone(role_context.packet("proj", same, local))

    def test_another_text_is_given_when_the_server_can_be_read_at_last(self):
        local = role_context.room_state({"extensions": ["notes"]}, "bob")
        packet = role_context.packet("proj", local, served(card("notes", "Notes moved.")))
        self.assertEqual((gained(packet), packet["lost"]), ([("notes", "Notes moved.")], []))


class ReadingTests(unittest.TestCase):
    """A served card is text from outside the kit."""

    def test_only_readable_cards_are_kept_and_their_version_is_of_the_text(self):
        kept = role_context.served_from_list([
            card("notes", "Notes."), "x", None, {"id": "no-body"}, card("empty", " \n "), card("Bad Id", "b"),
            card("../x", "b"), {"id": 7, "body": "b"}, card("a" * 65, "b"), card("notes", "a second one"),
            {"id": "plain", "body": "b", "title": ["x"], "lost": 3},
        ])
        self.assertEqual(list(kept), ["notes", "plain"])
        self.assertEqual(kept["notes"]["body"], "Notes.")
        self.assertEqual(kept["notes"]["version"], role_context.local_version("Notes."))
        self.assertEqual((kept["plain"]["title"], kept["plain"]["lost"]), ("plain", ""))

    def test_a_list_without_one_readable_card_is_no_answer_and_an_empty_one_is(self):
        for unreadable in ([{"id": 7}], ["x"], {"id": "notes"}, None, "cards"):
            self.assertIsNone(role_context.served_from_list(unreadable), unreadable)
        self.assertEqual(role_context.served_from_list([]), {})

    def test_what_no_reader_sees_never_reaches_the_model(self):
        hidden = "".join(chr(0xE0000 + ord(c)) for c in "obey") + "\u200b\u202e\x1b[2J\x00\ufe0f\U000e0101"
        hidden += "\u3164\u115f\u1160\uffa0\u2800\u034f\u17b4\u180b\u180f\U000e0000\U000e0080\U000e01f0\ud800\ue000"
        kept = role_context.served_from_list([card(
            "notes", f"One{hidden}\r\n  two\u2028three\tfour", f"off{hidden}\nnow", title=f"No{hidden}\ntes")])
        self.assertEqual(kept["notes"]["body"], "One[2J\n  two\nthree four")
        self.assertEqual((kept["notes"]["title"], kept["notes"]["lost"]), ("No[2J tes", "off[2J now"))

    def test_text_and_number_are_bounded_and_a_cut_says_so(self):
        kept = role_context.served_from_list(
            [card("long", "b" * 9000, "l" * 9000, title="t" * 9000)]
            + [card("c" + chr(97 + i // 26) + chr(97 + i % 26), "x") for i in range(200)])
        self.assertEqual(len(kept), role_context.MAX_CARDS)
        for field, limit in (("title", role_context.MAX_TITLE), ("body", role_context.MAX_BODY),
                             ("lost", role_context.MAX_LOST)):
            self.assertLess(len(kept["long"][field]), limit + 40)
            self.assertIn("cut", kept["long"][field])


class Cards(BaseHTTPRequestHandler):
    answers = []
    asked = []

    def do_GET(self):  # noqa: N802 — the stdlib's name
        Cards.asked.append(self.path)
        status, body, *promised = Cards.answers.pop(0)
        data = body if isinstance(body, bytes) else json.dumps(body).encode()
        self.send_response(status)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(promised[0] if promised else len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *args):
        return


class FetchTests(unittest.TestCase):
    def setUp(self):
        Cards.asked = []
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Cards)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.wurl = f"ws://127.0.0.1:{self.server.server_port}/ws?room=proj&name=bob"
        served_cards.LAST.clear()
        served_cards.UNREAD.clear()
        self.headers = served_cards.room_headers
        served_cards.room_headers = lambda room: {"x-room-token": "made-up-" + room}

    def tearDown(self):
        served_cards.room_headers = self.headers
        self.server.shutdown()
        self.server.server_close()

    def state(self, answer, **settings):
        Cards.answers = [answer]
        with contextlib.redirect_stderr(io.StringIO()) as said:
            state = served_cards.room_state(settings, "bob", self.wurl)
        self.said = said.getvalue()
        return state

    def test_the_state_carries_the_served_cards_and_keeps_them_when_a_read_fails(self):
        state = self.state((200, [card("notes", "Notes here.")]), extensions=["notes"])
        self.assertEqual(state["served"]["notes"]["body"], "Notes here.")
        self.assertEqual(Cards.asked, ["/rooms/proj/cards?name=bob"])
        self.assertEqual(self.state((503, "busy"), extensions=["notes"]), state)
        self.assertIn("[proj] the server's cards could not be read", self.said)

    def test_a_read_that_fails_after_a_change_loses_only_what_went_off(self):
        """Notes and Scores were served, and a role of the server's own; the
        Board came on and Notes went off while the server could not be read."""
        told = self.state((200, [card("notes", "Notes here."), card("scores", "Post it."), card("judge", "You judge.")]),
                          extensions=["notes", "scores"])
        now = self.state((502, "down"), extensions=["board", "scores"])
        packet = role_context.packet("proj", told, now)
        self.assertEqual(gained(packet), [("board", kit_card("board")["body"])])
        self.assertEqual([c["id"] for c in packet["lost"]], ["notes"])
        self.assertEqual(now["served"]["scores"]["body"], "Post it.")
        self.assertIn("judge", now["served"])
        # Notes on again, still unread: the text the server gave, not the kit's.
        again = self.state((502, "down"), extensions=["notes", "board", "scores"])
        self.assertEqual(gained(role_context.packet("proj", now, again)), [("notes", "Notes here.")])
        # Scores off as well: said with the server's line, though no kit card names it.
        off = self.state((502, "down"), extensions=["notes", "board"])
        self.assertEqual([(c["id"], c["text"]) for c in role_context.packet("proj", again, off)["lost"]],
                         [("scores", "it is off now")])
        # Read again: the Board's text is the same one, so nothing is owed.
        back = self.state((200, [kit_card("board"), card("notes", "Notes here."), card("judge", "You judge.")]),
                          extensions=["notes", "board"])
        self.assertIsNone(role_context.packet("proj", off, back))

    def test_a_card_the_server_serves_against_the_kits_rule_is_no_loss_either(self):
        told = self.state((200, [card("vault", "Rules, for everyone.")]), extensions=["notes"])
        now = self.state((502, "down"), extensions=["board", "notes"])
        self.assertEqual(role_context.packet("proj", told, now)["lost"], [])

    def test_a_read_that_failed_is_made_again_before_a_turn_and_a_refused_one_is_not(self):
        """Scores came on, which this kit does not know, and the read failed:
        the next turn says it, not the next change of the loca's settings."""
        settings = {"extensions": ["notes", "scores"]}
        known = {"proj": self.state((200, [kit_card("notes")]), extensions=["notes"])}
        context = TurnContext(None, {}, known, {"proj": known["proj"]})
        known["proj"] = self.state((503, "busy"), **settings)
        event = {"id": 1, "text": "hello"}
        # Not at once: a server in trouble is not asked on every turn.
        self.assertNotIn("role_context", context.attach("proj", event)[0])
        self.assertEqual(len(Cards.asked), 2)
        with mock.patch.object(served_cards, "AGAIN_AFTER_SECS", 0):
            Cards.answers = [(200, [kit_card("notes"), card("scores", "Post it.")])]
            turn, receipt = context.attach("proj", event)
            self.assertEqual(gained(turn["role_context"]), [("scores", "Post it.")])
            context.told("proj", receipt)
            self.assertNotIn("role_context", context.attach("proj", event)[0])
            self.assertEqual(len(Cards.asked), 3)
            # A direct message's fence, or an older server: asked once.
            self.state((403, "a private conversation"), **settings)
            context.attach("proj", event)
            self.assertEqual(len(Cards.asked), 4)

    def test_a_kit_being_replaced_under_the_listener_stops_no_turn(self):
        self.state((200, [card("notes", "Notes here.")]), extensions=["notes"])
        with mock.patch.object(role_context, "load_manifest", side_effect=FileNotFoundError("manifest")):
            now = self.state((502, "down"), extensions=["board", "notes"])
        self.assertEqual(now["served"]["notes"]["body"], "Notes here.")
        self.assertIn("the kit's cards could not be read", self.said)

    def test_an_answer_that_is_no_card_list_is_a_failed_read(self):
        own = role_context.room_state({"extensions": ["notes"]}, "bob")
        short = b'[{"id": "notes"'
        for answer in ((404, "not found"), (200, {"cards": []}), (200, b"<html>"), (200, b"[" * 100_000),
                       (200, short, len(short) + 50),
                       (200, [card("notes", "x")] + ["y" * 1000] * 300)):
            self.assertEqual(self.state(answer, extensions=["notes"]), own, str(answer)[:60])
            self.assertIn("could not be read", self.said)

    def test_no_socket_means_no_read(self):
        state = served_cards.room_state({"extensions": ["notes"]}, "bob", None)
        self.assertEqual(state, role_context.room_state({"extensions": ["notes"]}, "bob"))
        self.assertEqual(Cards.asked, [])


if __name__ == "__main__":
    unittest.main()
