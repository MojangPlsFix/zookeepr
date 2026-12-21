#!/usr/bin/env python3
"""Report completed cargo-mutants cases in a non-interactive shard log."""

import json
from pathlib import Path
import signal
import subprocess
import sys
import threading
import time


def identity(path):
    try:
        stat = path.stat()
        return stat.st_dev, stat.st_ino
    except OSError:
        return None


def read_json(path):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        # cargo-mutants rewrites outcomes.json in place as cases finish.
        return None


def run(output, command, interval=60):
    previous = identity(output)
    started = time.monotonic()
    finished = threading.Event()
    total, checked = None, 0

    def report(final=False):
        nonlocal total, checked
        current = identity(output)
        # cargo-mutants rotates a previous run out of the way before writing this one's list.
        if current is not None and current != previous:
            if total is None:
                mutants = read_json(output / "mutants.json")
                if isinstance(mutants, list):
                    total = len(mutants)
            if total is not None:
                outcomes = read_json(output / "outcomes.json")
                if isinstance(outcomes, dict):
                    count = outcomes.get("total_mutants")  # Does not count the unmutated baseline.
                    if isinstance(count, int) and checked <= count <= total:
                        checked = count
        minutes, seconds = divmod(int(time.monotonic() - started), 60)
        elapsed = f"{minutes}m {seconds:02d}s elapsed"
        if total is not None:
            print(f"mutants-progress: {checked} of {total} checked ({elapsed})", flush=True)
        elif not final:
            print(f"mutants-progress: waiting for the mutant list ({elapsed})", flush=True)

    def heartbeat():
        while not finished.wait(interval):
            report()

    with subprocess.Popen(command) as child:
        for sig in (signal.SIGINT, signal.SIGTERM):
            signal.signal(sig, lambda signum, _: child.send_signal(signum))
        monitor = threading.Thread(target=heartbeat)
        monitor.start()
        try:
            status = child.wait()
        finally:
            finished.set()
            monitor.join()
    report(final=True)
    return status if status >= 0 else 128 - status


if __name__ == "__main__":
    sys.exit(run(Path(sys.argv[1]), sys.argv[2:]))
