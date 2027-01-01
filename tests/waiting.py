"""The one way a suite waits: for something it can see, never for a length of time."""
import time


def until(check, what="condition", timeout=30, step=.05, progress=None):
    """The first true answer of `check`. `what` names it for the failure, or is
    called then to say more. With `progress`, `timeout` is how long that may
    stay the same."""
    end, before = time.monotonic() + timeout, progress and progress()
    while True:
        # Once more after the time is up: a busy computer may have slept past it.
        late = time.monotonic() >= end
        if found := check():
            return found
        if late:
            raise AssertionError(what() if callable(what) else f"Timed out waiting for {what}")
        time.sleep(step)
        if progress and (now := progress()) != before:
            end, before = time.monotonic() + timeout, now


def ended(read, expected=None, timeout=60, step=.1):
    """The run `read` answers, once it is over, and in which status."""
    row = until(lambda: (r := read())["status"] not in ("queued", "running") and r,
                lambda: f"still going: {read()}", timeout, step)
    allowed = (expected,) if isinstance(expected, str) else expected
    assert not allowed or row["status"] in allowed, row
    return row
