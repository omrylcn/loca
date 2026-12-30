"""What the kit does differently on Windows: replaces files others are reading, asks whether a process lives, ends it with its children.

On POSIX a file can be replaced or removed while another process reads it.
Windows refuses that with a ``PermissionError`` until the reader closes the
file, which for the kit's small state files is a moment later. The kit's
processes read each other's files all the time (heartbeat, lease, waiter), so
every one of them goes through here instead of ``os.replace``.
"""

from __future__ import annotations

import os
import signal
import subprocess
import time
from collections.abc import Callable
from pathlib import Path
from typing import TypeVar

WINDOWS = os.name == "nt"
# Just over a second in all: a reader holds a state file for milliseconds.
WAITS = (0.01, 0.02, 0.05, 0.1, 0.2, 0.3, 0.4)

T = TypeVar("T")


def patiently(act: Callable[[], T]) -> T:
    """``act()``; on Windows, again for about a second while the file is in use.

    A refusal that lasts is raised as it is. POSIX never waits: there a
    ``PermissionError`` is about rights, and no reader causes one.
    """
    if WINDOWS:
        for wait in WAITS:
            try:
                return act()
            except PermissionError:
                time.sleep(wait)
    return act()


def replace_file(source: str | Path, target: str | Path) -> None:
    """``os.replace`` that waits for a reader of ``target`` on Windows."""
    patiently(lambda: os.replace(source, target))


def pid_alive(pid: int) -> bool:
    """Whether a process exists, without signalling it on any platform.

    On Windows ``os.kill(pid, 0)`` is not a question: signal 0 is Ctrl-C
    there, and any other one ends the process. So ask the kernel through
    OpenProcess instead.
    """
    if pid <= 0:
        return False
    if os.name == "nt":
        import ctypes

        synchronize, still_running, access_denied = 0x00100000, 0x00000102, 5
        kernel = ctypes.WinDLL("kernel32", use_last_error=True)  # type: ignore[attr-defined]
        handle = kernel.OpenProcess(synchronize, False, pid)
        if not handle:
            # One that may not be asked (another user's) does exist.
            return ctypes.get_last_error() == access_denied  # type: ignore[attr-defined]
        try:
            return kernel.WaitForSingleObject(handle, 0) == still_running
        finally:
            kernel.CloseHandle(handle)
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def end_group(pid: int, force: bool = False) -> bool:
    """End process ``pid`` and what it started; False when it was already gone.

    POSIX signals the group ``pid`` leads, so the caller must have started it
    with ``start_new_session=True``: asked first, killed with ``force``.
    Windows has no groups and cannot ask a console process, so its tree is
    ended at once.
    """
    if WINDOWS:
        try:
            ended = subprocess.run(
                ["taskkill", "/PID", str(pid), "/T", "/F"],
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False,
            )
        except FileNotFoundError:  # no taskkill: at least the process itself
            os.kill(pid, signal.SIGTERM)
            return True
        return ended.returncode == 0
    try:
        os.killpg(pid, signal.SIGKILL if force else signal.SIGTERM)
    except ProcessLookupError:
        return False
    return True
