import importlib.util
import sys
import unittest
from pathlib import Path
from unittest import mock


SKILL_DIR = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SKILL_DIR))
SPEC = importlib.util.spec_from_file_location("loca_listen", SKILL_DIR / "listen.py")
listen = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(listen)


class FakeStream:
    def __init__(self):
        self.calls = []

    def reconfigure(self, **kwargs):
        self.calls.append(kwargs)


class WindowsCompatibilityTests(unittest.TestCase):
    def test_listener_forces_unicode_safe_protocol_streams(self):
        stdout = FakeStream()
        stderr = FakeStream()
        with mock.patch.object(listen.sys, "stdout", stdout), mock.patch.object(
            listen.sys, "stderr", stderr
        ):
            listen.configure_protocol_streams()
        expected = [{"encoding": "utf-8", "errors": "backslashreplace"}]
        self.assertEqual(stdout.calls, expected)
        self.assertEqual(stderr.calls, expected)

    def test_shell_normalizes_jq_crlf_and_reports_missing_process_tools(self):
        # connect.sh and the command groups it sources (connect.d/).
        script = "\n".join(
            path.read_text(encoding="utf-8")
            for path in [SKILL_DIR / "connect.sh", *sorted((SKILL_DIR / "connect.d").glob("*.sh"))]
        )
        self.assertIn("_jq_raw() { jq -r \"$@\" | tr -d '\\r'; }", script)
        raw_reads = [line for line in script.splitlines() if "jq -r" in line]
        self.assertEqual(raw_reads, ["_jq_raw() { jq -r \"$@\" | tr -d '\\r'; }"])
        self.assertIn("process inspection unavailable (pgrep/ps missing)", script)
        self.assertIn("listener coverage could not be inspected", script)

    def test_no_request_body_rides_on_the_curl_command_line(self):
        # Windows curl.exe decodes argv in the ANSI code page and mangles a
        # UTF-8 body; every body goes through _curl, which pipes it on stdin.
        import re

        offenders = []
        for path in [SKILL_DIR / "connect.sh", *sorted((SKILL_DIR / "connect.d").glob("*.sh")),
                     SKILL_DIR / "runtime.sh"]:
            joined = path.read_text(encoding="utf-8").replace("\\\n", " ")
            for line in joined.splitlines():
                code = line.strip()
                if code.startswith("#"):
                    continue
                if re.search(r"\bcurl\b", code) and re.search(
                    r"(^|\s)(-d|--data|--data-raw|--data-ascii|--data-urlencode)\s", code
                ):
                    offenders.append(f"{path.name}: {code[:120]}")
        self.assertEqual(offenders, [])
        script = (SKILL_DIR / "connect.sh").read_text(encoding="utf-8")
        self.assertIn("printf '%s' \"$body\" | curl ${args[@]+\"${args[@]}\"}", script)
        self.assertIn("args+=(--data-binary @-)", script)

    def test_claude_code_docs_name_no_platform_specific_stdout_path(self):
        # The Monitor template once needed '-' because MSYS rewrites
        # /dev/stdout. The Claude Code path now passes no stream path at all.
        docs = (SKILL_DIR / "references" / "runtimes.md").read_text(encoding="utf-8")
        claude = docs.split("## Claude Code", 1)[1].split("## Codex", 1)[0]
        self.assertNotIn("/dev/stdout", claude)
        self.assertIn("connect.sh await-call SERVER NAME", claude)

    def test_claude_wake_path_needs_only_the_standard_library(self):
        # Windows hosts have Python and nothing else we may assume: the
        # waiter and the session lease import only stdlib and kit modules.
        import ast

        kit = {path.stem for path in SKILL_DIR.glob("*.py")}
        for script in ("await_call.py", "session_lease.py", "claude_wake.py",
                       "claude_migrate.py", "wake_inbox.py", "wake_output.py"):
            tree = ast.parse((SKILL_DIR / script).read_text(encoding="utf-8"))
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    names = [alias.name for alias in node.names]
                elif isinstance(node, ast.ImportFrom) and node.level == 0:
                    names = [node.module or ""]
                else:
                    continue
                for name in names:
                    top = name.split(".")[0]
                    self.assertTrue(
                        top in sys.stdlib_module_names or top in kit,
                        f"{script} imports {name}, which is neither stdlib nor kit",
                    )


if __name__ == "__main__":
    unittest.main()
