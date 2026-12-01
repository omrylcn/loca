"""The idle gate of the persistent Codex adapter: alone, then wired into the adapter."""
import json
import os
import queue
import re
import sqlite3
import sys
import tempfile
import threading
import time
import unittest
from collections import Counter
from pathlib import Path
from unittest import mock

SKILL_DIR = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SKILL_DIR))
sys.path.insert(0, str(Path(__file__).resolve().parent))

import adapter_idle  # noqa: E402
from adapter_idle import HEALTH_HEARTBEAT_MS, SAFETY_NET_MS, IdleGate  # noqa: E402
from attention_store import AttentionStore, wall_time_ms  # noqa: E402
from codex_rpc import AppServer  # noqa: E402
from test_codex_adapter_v2 import AdapterFixture, RelayRecorder, append, delivery  # noqa: E402

VERSION_CHECK = "PRAGMA data_version"
HOUR_MS = 3_600_000
FAR = 10**12


class MonotonicClock:
    """The gate's interval clock, moved by the test."""

    def __init__(self, test):
        self.now = 1_000_000
        patcher = mock.patch.object(adapter_idle, "monotonic_ms", lambda: self.now)
        patcher.start()
        test.addCleanup(patcher.stop)


class WallClock:
    """The wall clock of the store and the adapter, moved by the test."""

    def __init__(self, test):
        self.now = wall_time_ms()
        for target in ("attention_store.wall_time_ms", "codex_adapter_v2.wall_time_ms"):
            patcher = mock.patch(target, lambda: self.now)
            patcher.start()
            test.addCleanup(patcher.stop)


def queue_client(poll_result=None):
    """An AppServer with no process behind it: its queue is fed by the test."""
    client = AppServer.__new__(AppServer)
    client.pending = []
    client.messages = queue.Queue()
    client.proc = mock.Mock()
    client.proc.poll.return_value = poll_result
    return client


class IdleGateTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.ledger = self.root / "state.sqlite3"
        self.store = AttentionStore(self.ledger)
        self.inbox = self.root / "inbox.jsonl"
        self.clock = MonotonicClock(self)
        self.gate = IdleGate(self.ledger, self.inbox, "reviewer", relays=True)
        self.addCleanup(self.gate.close)

    def test_inbox_change_is_seen_once(self):
        self.assertTrue(self.gate.inbox_due())  # first look, and the net
        self.assertFalse(self.gate.inbox_due())
        append(self.inbox, delivery(1))
        self.assertTrue(self.gate.inbox_due())
        self.assertFalse(self.gate.inbox_due())
        self.inbox.write_text("", encoding="utf-8")  # truncated
        self.assertTrue(self.gate.inbox_due())
        self.inbox.unlink()
        self.assertTrue(self.gate.inbox_due())
        self.assertFalse(self.gate.inbox_due())
        append(self.inbox, delivery(2))  # created again
        self.assertTrue(self.gate.inbox_due())

    def test_an_inbox_replaced_by_a_file_of_the_same_size_and_time_is_seen(self):
        append(self.inbox, delivery(1))
        before = os.stat(self.inbox)
        self.gate.inbox_due()
        replacement = self.root / "rotated.jsonl"
        replacement.write_bytes(self.inbox.read_bytes().replace(b"ping", b"pong"))
        os.utime(replacement, ns=(before.st_atime_ns, before.st_mtime_ns))
        os.replace(replacement, self.inbox)
        after = os.stat(self.inbox)
        self.assertEqual((after.st_size, after.st_mtime_ns), (before.st_size, before.st_mtime_ns))
        self.assertNotEqual(after.st_ino, before.st_ino)
        self.assertTrue(self.gate.inbox_due())

    def test_the_safety_net_reads_inbox_and_ledger_on_its_period(self):
        self.gate.inbox_due()
        self.gate.ledger_due(wall_time_ms())
        self.gate.settle()  # nothing timed
        self.clock.now += SAFETY_NET_MS - 1
        self.assertFalse(self.gate.inbox_due())
        self.assertFalse(self.gate.ledger_due(wall_time_ms()))
        self.clock.now += 1
        self.assertTrue(self.gate.inbox_due())
        self.assertTrue(self.gate.ledger_due(wall_time_ms()))
        self.assertFalse(self.gate.ledger_due(wall_time_ms()))

    def test_a_wall_clock_step_neither_suspends_nor_bunches_the_net_or_the_heartbeat(self):
        wall = wall_time_ms()
        self.gate.inbox_due()
        self.gate.ledger_due(wall)
        self.gate.settle()  # nothing timed
        self.gate.health_due(False)
        for step in (-HOUR_MS, +HOUR_MS):
            wall += step
            # The wall clock moved an hour; nothing on the interval clock did.
            self.assertFalse(self.gate.inbox_due())
            self.assertFalse(self.gate.ledger_due(wall))
            self.clock.now += SAFETY_NET_MS
            self.assertTrue(self.gate.inbox_due())
            self.assertTrue(self.gate.ledger_due(wall))
        # 10 s of interval time have passed: the 15 s heartbeat is not due yet.
        self.assertFalse(self.gate.health_due(False))
        self.clock.now += HEALTH_HEARTBEAT_MS - 2 * SAFETY_NET_MS
        self.assertTrue(self.gate.health_due(False))

    def test_only_a_commit_by_another_connection_wakes_the_ledger(self):
        now = wall_time_ms()
        self.gate.settle()
        self.assertTrue(self.gate.ledger_due(now))  # first look, and the net
        self.assertFalse(self.gate.ledger_due(now))
        self.store.progress_summary("reviewer")  # a read commits nothing
        self.assertFalse(self.gate.ledger_due(now))
        append(self.inbox, delivery(1))
        self.store.ingest_inbox(self.inbox, "reviewer")
        self.assertTrue(self.gate.ledger_due(now))
        self.assertFalse(self.gate.ledger_due(now))
        # An inbox whose cursor did not move commits nothing either.
        self.store.ingest_inbox(self.inbox, "reviewer")
        self.assertFalse(self.gate.ledger_due(now))

    def test_a_deferred_attention_is_due_at_its_retry_time(self):
        append(self.inbox, delivery(1))
        self.store.ingest_inbox(self.inbox, "reviewer")
        epoch = self.store.claim_lease("reviewer", "owner", 60_000)
        self.store.defer_attention(
            self.store.next_pending("reviewer")["attention_id"], "test", 1_000, "owner", epoch,
            now_ms=50_000,
        )
        self.gate.ledger_due(0)
        self.gate.settle()
        self.assertEqual(self.gate.timed_due_ms, 51_000)
        self.assertFalse(self.gate.ledger_due(50_999))
        self.assertTrue(self.gate.ledger_due(51_000))

    def test_a_failed_relay_is_due_at_its_retry_time_only_when_relaying(self):
        epoch = self.store.claim_lease("reviewer", "owner", 60_000)
        with self.store.connect() as connection:
            connection.execute(
                "INSERT INTO relay_items (op_id, identity, room, target, turn_id, item_id, text,"
                " covered_attention_ids_json, relay_kind, created_at_ms, lease_epoch,"
                " next_attempt_at_ms) VALUES ('op', 'reviewer', 'sb-dev', '-', 't', 'i', 'x',"
                " '[]', 'final', 1, ?, 70000)",
                (epoch,),
            )
        self.gate.settle()
        self.assertEqual(self.gate.timed_due_ms, 70_000)
        shadow = IdleGate(self.ledger, self.inbox, "reviewer", relays=False)
        self.addCleanup(shadow.close)
        shadow.settle()
        self.assertIsNone(shadow.timed_due_ms)

    def test_timed_work_covers_every_time_filter_of_the_store(self):
        """A new time-based transition in the store must be added to the
        gate's wake list (adapter_idle docstring), or it waits for the net."""
        source = (SKILL_DIR / "attention_store.py").read_text(encoding="utf-8")
        in_sql = Counter(re.findall(r"(\w+_ms)\s*<=?\s*\?", source))
        in_python = Counter(re.findall(r"\[\"(\w+_ms)\"\]\)\s*<=?\s*now", source))
        # next_attempt_at_ms: next_pending and pending_relays, read by TIMED_WORK.
        # started_at_ms: the missing-turn grace, applied while a dispatch
        # resumes a thread. lease_expires_at_ms: the adapter's renewal timer.
        self.assertEqual(in_sql, Counter({"next_attempt_at_ms": 2, "started_at_ms": 1}))
        self.assertEqual(in_python, Counter({"lease_expires_at_ms": 2}))
        tables = {re.search(r"FROM (\w+)", query)[1] for query in adapter_idle.TIMED_WORK.values()}
        self.assertEqual(tables, {"attentions", "relay_items"})

    def test_health_is_due_after_activity_and_on_the_heartbeat(self):
        self.assertTrue(self.gate.health_due(False))
        self.assertFalse(self.gate.health_due(False))
        self.assertTrue(self.gate.health_due(True))
        self.clock.now += HEALTH_HEARTBEAT_MS
        self.assertTrue(self.gate.health_due(False))

    def test_the_wait_lasts_one_poll_from_the_cycle_start_or_less_for_a_retry(self):
        now_ms = wall_time_ms()
        for net in (self.gate.inbox_net, self.gate.ledger_net, self.gate.heartbeat):
            net.due_ms = FAR
        self.gate.timed_due_ms = None
        started = time.monotonic()
        self.assertAlmostEqual(self.gate.wait_until(started, 0.1, now_ms), started + 0.1, places=6)
        self.gate.timed_due_ms = now_ms + 30
        self.assertLess(self.gate.wait_until(started, 0.1, now_ms), time.monotonic() + 0.031)
        self.gate.timed_due_ms = now_ms  # already due: wait the poll, never spin
        self.assertAlmostEqual(self.gate.wait_until(started, 0.1, now_ms), started + 0.1, places=6)

    def test_the_gate_connection_does_not_block_a_truncating_checkpoint(self):
        self.gate.ledger_due(wall_time_ms())
        self.gate.settle()
        for n in range(20):
            append(self.inbox, delivery(n))
            self.store.ingest_inbox(self.inbox, "reviewer")
        self.gate.ledger_due(wall_time_ms())
        self.gate.settle()
        wal = Path(f"{self.ledger}-wal")
        self.assertGreater(wal.stat().st_size, 0)
        with sqlite3.connect(self.ledger) as connection:
            busy, _, _ = connection.execute("PRAGMA wal_checkpoint(TRUNCATE)").fetchone()
        self.assertEqual(busy, 0)
        self.assertEqual(wal.stat().st_size, 0)


class AppServerWaitTests(unittest.TestCase):
    def test_wait_returns_early_on_a_message_and_keeps_it_pending(self):
        client = queue_client()
        message = {"method": "turn/completed", "params": {}}
        threading.Timer(0.05, client.messages.put, (message,)).start()
        started = time.monotonic()
        client.wait(started + 5.0)
        self.assertLess(time.monotonic() - started, 4.0)
        self.assertEqual(client.pending, [message])

    def test_wait_without_a_message_lasts_until_its_end_even_with_no_app_server(self):
        for poll_result in (None, 1):  # alive, then gone: never a spin
            client = queue_client(poll_result)
            started = time.monotonic()
            client.wait(started + 0.15)
            self.assertGreaterEqual(time.monotonic() - started, 0.14)
            self.assertEqual(client.pending, [])

    def test_wait_with_a_message_pending_returns_at_not_before(self):
        client = queue_client()
        client.pending.append({"method": "item/agentMessage/delta"})
        started = time.monotonic()
        client.wait(started + 5.0, not_before=started + 0.05)
        elapsed = time.monotonic() - started
        self.assertGreaterEqual(elapsed, 0.045)
        self.assertLess(elapsed, 4.0)

    def test_read_message_with_a_past_deadline_takes_only_what_is_queued(self):
        client = queue_client()
        self.assertIsNone(client.read_message(0.0))
        client.messages.put({"id": 1})
        self.assertEqual(client.read_message(0.0), {"id": 1})


class SqlCounter:
    """Every statement the adapter runs, on its gate's connection and on each
    connection its store opens."""

    def __init__(self, adapter):
        self.statements = []
        self.connections = 0
        adapter.idle.connection.set_trace_callback(self.statements.append)
        original = adapter.store.connect

        def connect():
            self.connections += 1
            connection = original()
            connection.set_trace_callback(self.statements.append)
            return connection

        adapter.store.connect = connect

    def reset(self):
        self.statements.clear()
        self.connections = 0


class IdleAdapterTests(unittest.TestCase):
    """Intervals (lease renewal, nets, heartbeat) are pushed out of reach
    unless a test is about one, so a slow machine cannot land one inside an
    assertion; retry times run on a wall clock the test moves."""

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def fixture(self, close=True, **kwargs):
        fixture = AdapterFixture(self.root, **kwargs)
        if close:
            self.addCleanup(fixture.adapter.close)
        fixture.adapter.health_file = self.root / "health.json"
        fixture.sql = SqlCounter(fixture.adapter)
        self.settle(fixture)
        idle = fixture.adapter.idle
        for interval in (fixture.adapter.lease_renewal, idle.inbox_net, idle.ledger_net, idle.heartbeat):
            interval.due_ms = FAR
        return fixture

    def settle(self, fixture):
        for _ in range(6):
            fixture.sql.reset()
            fixture.adapter.cycle()
            if fixture.sql.statements == [VERSION_CHECK]:
                fixture.sql.reset()
                return
        self.fail(f"the adapter never went idle: {fixture.sql.statements}")

    def assert_idle(self, fixture, cycles=20):
        fixture.sql.reset()
        for _ in range(cycles):
            fixture.adapter.cycle()
        self.assertEqual(fixture.sql.statements, [VERSION_CHECK] * cycles)
        self.assertEqual(fixture.sql.connections, 0)

    def ledger_files(self):
        return [
            (path.stat().st_size, path.stat().st_mtime_ns) if path.exists() else None
            for path in (self.root / "state.sqlite3", self.root / "state.sqlite3-wal")
        ]

    def started_turns(self, fixture):
        return sum(method in ("turn/start", "turn/steer") for method, _ in fixture.fake.requests)

    def answer(self, fixture):
        fixture.fake.pending.append({"method": "item/completed", "params": {
            "threadId": "thread-1", "turnId": "turn-1",
            "item": {"id": "a", "type": "agentMessage", "phase": "final_answer", "text": "done"},
        }})

    def store_elsewhere(self, record):
        """An attention committed by a second connection, not via the inbox."""
        other_inbox = self.root / "other.jsonl"
        append(other_inbox, record)
        AttentionStore(self.root / "state.sqlite3").ingest_inbox(other_inbox, "reviewer")

    def test_an_idle_cycle_runs_only_the_version_check_and_writes_nothing(self):
        fixture = self.fixture()
        health = fixture.adapter.health_file
        before = (health.stat().st_mtime_ns, health.read_bytes(), self.ledger_files())
        self.assert_idle(fixture, cycles=50)
        self.assertEqual((health.stat().st_mtime_ns, health.read_bytes(), self.ledger_files()), before)

    def test_streamed_messages_that_change_nothing_neither_read_the_ledger_nor_write_health(self):
        fixture = self.fixture()
        health = fixture.adapter.health_file.read_bytes()
        fixture.fake.pending.extend({"method": "item/agentMessage/delta", "params": {}} for _ in range(5))
        fixture.sql.reset()
        self.assertEqual(fixture.adapter.cycle()["events"], 5)
        self.assertEqual(fixture.sql.statements, [VERSION_CHECK])
        self.assertEqual(fixture.adapter.health_file.read_bytes(), health)

    def test_a_new_inbox_line_is_dispatched_by_the_next_cycle(self):
        fixture = self.fixture()
        append(fixture.inbox, delivery(1))
        self.assertEqual(fixture.adapter.cycle()["dispatched"], 1)
        self.assertEqual(self.started_turns(fixture), 1)
        self.assertTrue(json.loads(fixture.adapter.health_file.read_text())["stored"])

    def test_an_app_server_answer_is_relayed_in_the_cycle_that_reads_it(self):
        fixture = self.fixture()
        append(fixture.inbox, delivery(1))
        fixture.adapter.cycle()
        self.settle(fixture)
        self.answer(fixture)
        self.assertEqual(fixture.adapter.cycle()["relayed"], 1)
        self.assertEqual([call["text"] for call in fixture.relay.calls], ["done"])
        self.settle(fixture)

    def test_a_commit_from_a_second_connection_wakes_the_adapter(self):
        fixture = self.fixture()
        self.assert_idle(fixture)
        self.store_elsewhere(delivery(1))
        self.assertEqual(fixture.adapter.cycle()["dispatched"], 1)

    def test_a_deferred_attention_is_dispatched_when_its_retry_time_arrives(self):
        fixture = self.fixture()
        wall = WallClock(self)
        self.store_elsewhere(delivery(1))
        adapter = fixture.adapter
        pending = fixture.store.next_pending("reviewer")
        fixture.store.defer_attention(pending["attention_id"], "test", 1_000, adapter.owner, adapter.epoch)
        self.assertEqual(adapter.cycle()["dispatched"], 0)  # the commit wakes it: not due yet
        self.settle(fixture)
        wall.now += 999
        self.assert_idle(fixture)
        wall.now += 1
        self.assertEqual(adapter.cycle()["dispatched"], 1)

    def test_a_failed_relay_is_retried_at_its_retry_time(self):
        fixture = self.fixture(relay=RelayRecorder(fail_first=True))
        wall = WallClock(self)
        append(fixture.inbox, delivery(1))
        fixture.adapter.cycle()
        self.answer(fixture)
        fixture.adapter.cycle()
        self.assertEqual(len(fixture.relay.calls), 1)
        self.settle(fixture)
        wall.now += 999  # the first retry comes after 1 s
        self.assert_idle(fixture)
        self.assertEqual(len(fixture.relay.calls), 1)
        wall.now += 1
        self.assertEqual(fixture.adapter.cycle()["relayed"], 1)
        self.assertEqual(len(fixture.relay.calls), 2)

    def test_the_inbox_net_finds_a_line_the_stat_missed(self):
        fixture = self.fixture()
        gate = fixture.adapter.idle
        append(fixture.inbox, delivery(1))
        stat = os.stat(fixture.inbox)  # the stat already "saw" the new line
        gate.inbox_seen = (stat.st_dev, stat.st_ino, stat.st_size, stat.st_mtime_ns)
        for _ in range(5):
            self.assertEqual(fixture.adapter.cycle()["dispatched"], 0)
        gate.inbox_net.due_ms = 0  # the net's period has passed
        self.assertEqual(fixture.adapter.cycle()["dispatched"], 1)

    def test_the_ledger_net_finds_a_commit_the_gate_missed_even_after_a_clock_step(self):
        fixture = self.fixture()
        wall = WallClock(self)
        wall.now -= HOUR_MS
        gate = fixture.adapter.idle
        gate.ledger_version = lambda: gate.version_seen  # blind to commits...
        gate.settle = lambda: None  # ...and to retry times
        gate.timed_due_ms = None
        self.store_elsewhere(delivery(1))
        for _ in range(5):
            self.assertEqual(fixture.adapter.cycle()["dispatched"], 0)
        gate.ledger_net.due_ms = 0  # the net's period has passed
        self.assertEqual(fixture.adapter.cycle()["dispatched"], 1)

    def test_the_main_loop_reacts_to_an_inbox_line_without_the_net(self):
        stop = threading.Event()
        ready = threading.Event()
        state = {}

        def run():  # the adapter lives on the loop's thread, as in production
            try:
                fixture = self.fixture(close=False)
                state["fixture"] = fixture
                ready.set()
                fixture.adapter.serve(0.1, stop.is_set)
            except Exception as error:  # noqa: BLE001 - reported below
                state["error"] = error
                ready.set()
            finally:
                if "fixture" in state:
                    state["fixture"].adapter.close()

        loop = threading.Thread(target=run)
        loop.start()
        try:
            self.assertTrue(ready.wait(30))
            fixture = state["fixture"]
            time.sleep(0.3)
            append(fixture.inbox, delivery(1))
            deadline = time.monotonic() + 30
            while not self.started_turns(fixture) and time.monotonic() < deadline:
                time.sleep(0.01)
        finally:
            stop.set()
            loop.join(30)
        self.assertNotIn("error", state)
        self.assertEqual(self.started_turns(state["fixture"]), 1)


if __name__ == "__main__":
    unittest.main()
