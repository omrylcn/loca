"""A held message end to end: the kit posts, the Master approves, the loca gets it once, the agent hears how it went.

A real server (target/debug/room-server) and the shipped kit: the agent's
Outbox policy asks for approval outside its places, so `connect.sh send` in
an ordinary loca gets 202 and says HELD; the Master (the approver of an
agent with no coworker) approves it from their own person session; the
message is in the loca exactly once, marked as checked, and a resend of the
same operation replays it; the `Outbox: approved` notice reaches the agent's
next context through its listener (Claude Monitor stdout and the durable
inbox Codex and the Claude Code waiter read).
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest
import urllib.error
import urllib.request
from pathlib import Path

from e2e_waits import WAIT_SECONDS, until
import test_listener_backfill_e2e as harness
from test_listener_backfill_e2e import SKILL_DIR, REPO_ROOT, free_port, request_json

SKILL_DIR = Path(os.environ.get("LOCA_TEST_SKILL_DIR", str(SKILL_DIR)))
sys.path.insert(0, str(SKILL_DIR))

ROOT_KEY = "e2e-admin"
AGENT = "outbox-agent"
ROOM = "outbox-room"


def call(base, path, *, method="GET", headers=None, body=None):
    encoded = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(f"{base}{path}", data=encoded, method=method)
    if encoded is not None:
        request.add_header("content-type", "application/json")
    for key, value in (headers or {}).items():
        request.add_header(key, value)
    try:
        with urllib.request.urlopen(request, timeout=10) as response:
            payload = response.read()
            return response.status, json.loads(payload) if payload else None
    except urllib.error.HTTPError as error:
        raw = error.read()
        try:
            return error.code, json.loads(raw)
        except ValueError:
            return error.code, raw.decode(errors="replace")


def signed_in(base, header, key, name, kind):
    """A session of `kind` for the key, and the principal behind it."""
    status, session = call(base, "/sessions", method="POST", headers={header: key},
                           body={"name": name, "kind": kind})
    assert status < 300, f"session for {name}: {status} {session}"
    token = {"x-session-token": session["session_token"]}
    status, profile = call(base, "/profile", headers=token)
    assert status == 200, f"profile of {name}: {status} {profile}"
    return token, profile["principal"]["id"]


class OutboxEndToEndTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        harness.DurableBackfillEndToEndTests.setUpClass()

    def test_held_approved_delivered_once_and_the_notice_reaches_the_next_context(self):
        server = listener = server_log = None
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = free_port()
            base = f"http://127.0.0.1:{port}"
            try:
                # The Outbox works while the coworker rules are on, and those
                # only where every writer is proven: no shared Building key,
                # invitations and sessions required.
                server, server_log = harness.DurableBackfillEndToEndTests.start_server(
                    self, port, root / "server.db", root / "server.log",
                    extra_env={"ROOM_TOKEN": "", "REQUIRE_SESSIONS": "1", "REQUIRE_INVITE": "1"})
                member = request_json(f"{base}/members", method="POST", admin_token=ROOT_KEY,
                                      body={"name": AGENT, "kind": "agent"})
                request_json(f"{base}/rooms", method="POST", admin_token=ROOT_KEY, body={"name": ROOM})
                env_file = root / f"{AGENT}.env"
                env_file.write_text(f"ROOM_SERVER_URL={base}\nLOCA_NAME={AGENT}\n"
                                    f"LOCA_MEMBERSHIP={member['token']}\n")
                env_file.chmod(0o600)
                env = {key: value for key, value in os.environ.items()
                       if not key.startswith(("LOCA_", "DAVET_", "ROOM_"))}
                env.update(HOME=str(root), LOCA_ENV=str(env_file))

                # The Master approves from their own person session; the agent
                # has no coworker, so the Master is its approver.
                master, _master_id = signed_in(base, "x-admin-token", ROOT_KEY, "master", "user")
                _agent_session, agent_id = signed_in(base, "x-room-token", member["token"], AGENT, "agent")
                request_json(f"{base}/building/settings", method="PUT", admin_token=ROOT_KEY,
                             body={"coworker_rules": True})
                status, policy = call(base, f"/people/{agent_id}/outbox-policy", method="PUT",
                                      headers=master, body={"policy": "outside"})
                self.assertEqual(status, 200, policy)
                self.assertEqual(policy["policy"], "outside")
                self.assertTrue(policy["approver_is_master"])

                stdout = root / "monitor.jsonl"
                # The durable inbox where the Claude Code waiter reads it.
                from claude_wake import WakePaths
                paths = WakePaths(AGENT, home=root)
                paths.inbox.parent.mkdir(parents=True)
                inbox = paths.inbox
                lines = lambda: [json.loads(line) for line in stdout.read_text().splitlines()] if stdout.exists() else []
                records = lambda: [json.loads(line) for line in inbox.read_text().splitlines()] if inbox.exists() else []

                def notices(rows):
                    return [item for row in rows
                            for item in ((row.get("event") or row).get("notification_context") or {}).get("items", [])]

                with stdout.open("ab") as output, (root / "listener.log").open("ab") as errors:
                    listener = subprocess.Popen(
                        ["python3", str(SKILL_DIR / "listen.py"),
                         f"ws://127.0.0.1:{port}/ws?room=&name={AGENT}&type=agent", "-",
                         "--cursor", str(root / "cursor.json"), "--turn-log", str(inbox)],
                        cwd=REPO_ROOT, env=env, stdout=output, stderr=errors)
                    request_json(f"{base}/rooms/{ROOM}/call", method="POST", admin_token=ROOT_KEY,
                                 body={"name": AGENT})
                    until(lambda: "DAVET_outbox_room" in env_file.read_text(),
                          lambda: "the listener kept no invite for the loca:\n"
                          + (root / "listener.log").read_text(errors="replace"))

                    # The kit posts: held, done, the receipt written.
                    receipt = root / "receipts" / "reply"
                    receipt.parent.mkdir()
                    send_env = {**env, "LOCA_OP_ID": "e2e-held-1", "LOCA_REPLY_RECEIPT": str(receipt)}
                    sent = subprocess.run(
                        [str(SKILL_DIR / "connect.sh"), "send", base, ROOM, AGENT, "-", "the build is green"],
                        env=send_env, capture_output=True, text=True, timeout=WAIT_SECONDS)
                    self.assertEqual(sent.returncode, 0, sent.stderr)
                    self.assertIn("HELD (202)", sent.stderr)
                    held = json.loads(sent.stdout)
                    self.assertTrue(held["held"])
                    self.assertEqual(receipt.read_text().strip(), "e2e-held-1")
                    status, page = call(base, f"/rooms/{ROOM}/messages", headers={"x-admin-token": ROOT_KEY})
                    self.assertEqual([m for m in page if m["sender"] == AGENT], [], "a held message is not in the loca")

                    # Resent while pending: the same hold, nothing new.
                    again = subprocess.run(
                        [str(SKILL_DIR / "connect.sh"), "send", base, ROOM, AGENT, "-", "the build is green"],
                        env=send_env, capture_output=True, text=True, timeout=WAIT_SECONDS)
                    self.assertEqual(again.returncode, 0, again.stderr)
                    self.assertEqual(json.loads(again.stdout)["hold_id"], held["hold_id"])

                    # The Master approves it from the Outbox.
                    status, waiting = call(base, "/outbox", headers=master)
                    self.assertEqual(status, 200, waiting)
                    self.assertEqual([h["id"] for h in waiting["holds"]], [held["hold_id"]])
                    status, decided = call(base, f"/outbox/{held['hold_id']}/approve", method="POST", headers=master)
                    self.assertEqual(status, 200, decided)
                    delivered = decided["message"]

                    status, page = call(base, f"/rooms/{ROOM}/messages", headers={"x-admin-token": ROOT_KEY})
                    mine = [m for m in page if m["sender"] == AGENT]
                    self.assertEqual([m["text"] for m in mine], ["the build is green"], "delivered exactly once")
                    self.assertEqual(mine[0]["id"], delivered["id"])
                    self.assertTrue(mine[0].get("checked_by"))

                    # The same operation now replays the delivered message.
                    replay = subprocess.run(
                        [str(SKILL_DIR / "connect.sh"), "send", base, ROOM, AGENT, "-", "the build is green"],
                        env=send_env, capture_output=True, text=True, timeout=WAIT_SECONDS)
                    self.assertEqual(replay.returncode, 0, replay.stderr)
                    self.assertEqual(json.loads(replay.stdout)["id"], delivered["id"])
                    status, page = call(base, f"/rooms/{ROOM}/messages", headers={"x-admin-token": ROOT_KEY})
                    self.assertEqual(len([m for m in page if m["sender"] == AGENT]), 1)

                    # The outcome reaches the agent's next context, both ways.
                    approved = lambda rows: [n for n in notices(rows) if n["title"] == "Outbox: approved"]
                    until(lambda: approved(lines()), lambda: "no Outbox notice on the Monitor:\n"
                          + (root / "listener.log").read_text(errors="replace"))
                    until(lambda: approved(records()), "no Outbox notice in the durable inbox")
                    carried = approved(records())
                    self.assertEqual(len({n["id"] for n in carried}), 1, carried)
                    notice = carried[0]
                    self.assertIn("was sent", notice["body"])

                    # Every durable delivery carries the recent notices as
                    # context: a turn that lands after the notice carries it
                    # too. The Master answers in the loca, so one certainly
                    # does; the delivered message's own turn may as well.
                    status, said = call(base, f"/rooms/{ROOM}/messages", method="POST", headers=master,
                                        body={"sender": "master", "sender_type": "user",
                                              "text": f"@{AGENT} thanks, seen"})
                    self.assertLess(status, 300, said)
                    carrier = lambda r: any(n["id"] == notice["id"] for n in notices([r]))
                    until(lambda: any(r["event"].get("id") == said["id"] and carrier(r) for r in records()),
                          "the Master's answer did not carry the notice into the inbox")
                    carriers = [r for r in records() if carrier(r)]
                    self.assertEqual([r["delivery_id"] for r in carriers if r["event"].get("t") == "notification"],
                                     [f"notification:{notice['id']}"], carriers)
                    self.assertLessEqual(
                        {r["event"].get("id") for r in carriers if r["event"].get("t") != "notification"},
                        {delivered["id"], said["id"]}, carriers)

                    # What the Claude Code waiter gives a session that was
                    # given nothing yet: the notice once, in one wake, riding
                    # a turn; its own notification record is acknowledged
                    # without waking anyone (wake_inbox.drop_given_notices).
                    import orchestrator_queue
                    from wake_inbox import drop_given_notices, scan
                    pending, _offset = scan(paths, orchestrator_queue.load_state(paths.cursor))
                    view = drop_given_notices(paths, "session-one", pending)
                    shown = [n for n in notices(r["event"] for r in view) if n["id"] == notice["id"]]
                    self.assertEqual(len(shown), 1, view)
                    self.assertNotIn(f"notification:{notice['id']}", [r["delivery_id"] for r in view])
                    self.assertIn(f"notification:{notice['id']}",
                                  orchestrator_queue.load_state(paths.cursor)["acked_delivery_ids"])

                    import wake_output
                    from codex_adapter_v2 import attention_prompt
                    record = next(r for r in records() if approved([r]))
                    printed = wake_output.turn_line(record, base, AGENT, str(env_file))
                    self.assertIn("Outbox: approved", printed)
                    attention = {"attention_id": "a-1", "room": ROOM, "server": base,
                                 "priority": "notification", "reply_required": 0, "attempts": 0,
                                 "event_json": json.dumps(record["event"])}
                    self.assertIn("Outbox: approved", attention_prompt(AGENT, attention, []))
            finally:
                harness.DurableBackfillEndToEndTests.stop_process(listener)
                harness.DurableBackfillEndToEndTests.stop_process(server, server_log)


if __name__ == "__main__":
    unittest.main()
