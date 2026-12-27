#!/usr/bin/env python3
"""The size budgets of the shipped programs (AC-BUD-16, AC-VT-05), on the binaries a release packs (`just size-check`).

  python3 ci/size-check.py FILE…       fails on a program over its limit, and on a file it knows no budget for
  python3 ci/size-check.py --selftest

A budget is the user's: only he raises one (DECISIONS 2026-12-18, "The programs back under their size budget"). A program
that is over it for now gets a `held` size: the check then fails when it grows past that, says what is missing to the
budget each time, and fails again once it is back under the budget, so that the entry goes. Measure with the release
profile (fat LTO): the builds of a pull request are larger.
"""
import contextlib
import io
import sys
import tempfile
from pathlib import Path
from typing import NamedTuple

MB = 1_000_000


class Budget(NamedTuple):
    what: str
    budget: int
    held: int | None = None


# By file name and format: the Windows core has no budget of its own.
BUDGETS = {
    ("zookeepr", "ELF"): Budget("zookeepr (static musl)", 10 * MB),
    ("zookeepr-app", "ELF"): Budget("zookeepr-app (Linux)", 40 * MB),
    ("zookeepr-app.exe", "PE"): Budget("zookeepr-app.exe (Windows)", 25 * MB, held=30_100_000),
}


def kind(head: bytes) -> str:
    return "ELF" if head[:4] == b"\x7fELF" else "PE" if head[:2] == b"MZ" else "?"


def judge(b: Budget, size: int) -> tuple[bool, str]:
    """(within what is allowed, the line that says so)."""
    line = f"{b.what}: {size / MB:.2f} MB of {b.budget / MB:g}"
    over = size - b.budget
    if over <= 0:
        if b.held is not None:
            return False, f"{line}: back under its budget, remove `held` from ci/size-check.py"
        return True, f"{line}, {-over / MB:.2f} MB left"
    if b.held is None:
        return False, f"{line}: {over / MB:.2f} MB over. Find what grew; only the user raises a budget"
    if size > b.held:
        return False, f"{line}: {over / MB:.2f} MB over and larger than the {b.held / MB:.2f} MB it was held at"
    return True, f"{line}: STILL {over / MB:.2f} MB OVER ITS BUDGET, held at {b.held / MB:.2f} MB"


def check(files: list[str], budgets: dict) -> int:
    failed = False
    for name in files:
        path = Path(name)
        try:
            with path.open("rb") as f:
                b = budgets.get((path.name, kind(f.read(4))))
            size = path.stat().st_size
        except OSError as e:
            print(f"size-check: FAIL: {name}: {e.strerror}", file=sys.stderr)
            failed = True
            continue
        ok, line = judge(b, size) if b else (False, f"{name}: no budget is known for this file")
        print(f"size-check: {'ok' if ok else 'FAIL'}: {line}", file=sys.stdout if ok else sys.stderr)
        failed |= not ok
    return int(failed)


def selftest() -> int:
    under, held = Budget("p", 10), Budget("p", 10, held=12)
    for b, size, want in ((under, 10, True), (under, 11, False), (held, 12, True), (held, 13, False), (held, 10, False)):
        assert judge(b, size)[0] == want, (b, size)
    quiet = io.StringIO()
    with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(quiet), contextlib.redirect_stderr(quiet):
        elf, pe = Path(tmp, "p"), Path(tmp, "p.exe")
        elf.write_bytes(b"\x7fELF" + bytes(6))
        pe.write_bytes(b"MZ" + bytes(9))
        budgets = {("p", "ELF"): under, ("p.exe", "PE"): under}
        assert check([str(elf)], budgets) == 0
        assert check([str(elf), str(pe)], budgets) == 1, "one of two is over"
        assert check([str(Path(tmp, "missing"))], budgets) == 1
        assert check([str(elf)], {}) == 1, "a file without a budget"
    print("size-check --selftest: ok")
    return 0


if __name__ == "__main__":
    if sys.argv[1:] == ["--selftest"]:
        sys.exit(selftest())
    if len(sys.argv) < 2 or sys.argv[1].startswith("-"):
        sys.exit("usage: size-check.py FILE… | --selftest")
    sys.exit(check(sys.argv[1:], BUDGETS))
