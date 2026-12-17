"""Ends a kit process with os._exit, so a daemon thread still inside OpenSSL cannot crash it at exit.

A normal Python exit ends in the C library's ``exit()``, which runs OpenSSL's
exit handler (``OPENSSL_cleanup``): it frees OpenSSL's global tables. A daemon
thread can be inside OpenSSL at that moment, loading the system CA store for a
``urllib`` request or in a TLS handshake, and it then reads freed memory: the
process dies of SIGSEGV instead of ending with its code. ``os._exit`` runs no
exit handler. A kit process writes its files durably as it goes (flushed and
synced per line), so the standard streams are all that is left to flush.
"""

import os
import signal
import sys
import traceback


def flushed(code):
    """Flush stdout and stderr; ``code``, or 120 (Python's own answer) for a 0 that could not be."""
    for stream in (sys.stdout, sys.stderr):
        if stream is None or stream.closed:  # a process with no console
            continue
        try:
            stream.flush()
        except (OSError, ValueError):
            code = code or 120
    return code


def exit_now(code):
    """Flush stdout and stderr, then end the process with ``code`` at once."""
    os._exit(flushed(code))


def exit_after(main):
    """Run ``main`` as the process's entry point and end with its result.

    The code is the one ``raise SystemExit(main())`` would give: an int as
    it is, ``None`` as 0, a ``SystemExit`` raised inside by its code, an
    uncaught exception printed with its traceback as 1. Ctrl-C ends it by
    SIGINT, so a shell script running it stops too.
    """
    try:
        code = main()
    except SystemExit as stop:
        code = stop.code
    except KeyboardInterrupt:
        code = flushed(130)
        if os.name == "posix":
            signal.signal(signal.SIGINT, signal.SIG_DFL)
            os.kill(os.getpid(), signal.SIGINT)
    except BaseException:  # the entry point's last word: print it, then end
        traceback.print_exc()
        code = 1
    if code is None:
        code = 0
    elif not isinstance(code, int):
        print(code, file=sys.stderr)
        code = 1
    exit_now(code)
