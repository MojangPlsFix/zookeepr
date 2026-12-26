#!/usr/bin/env python3
"""Keeps cargo's target directory small. Cargo never deletes: whenever a dependency, a feature or the profile changes, our
crates and their 150 test programs get a new hash, and the old ones stay (264 GB of them on the user's PC, 2026-12-26).

  ci/target-prune.py [--limit GB] [TARGET]   (default: target)
  ci/target-prune.py --selftest

Goes, in every profile directory below TARGET that no cargo uses right now:
- the build of a crate of ours when the same one, with other dependencies, was built over an hour later;
- the incremental state that no build has written for a day (it would save half a minute, once);
- with --limit: all of these directories, when they are larger still. The next build is then a cold one, of a few minutes.
"""
import json
import os
import shutil
import sys
import tempfile
import time
from pathlib import Path

HOUR = 3600
# What tells two builds of one crate apart, other than the versions of what it depends on.
SAME = ("rustc", "features", "target", "profile", "path", "rustflags", "config", "compile_kind")


def held(profile: Path) -> bool:
    """Whether a cargo builds there now."""
    for lock in profile.glob(".cargo*lock"):
        with open(lock, "r+b") as file:
            try:
                if os.name == "nt":
                    import msvcrt
                    msvcrt.locking(file.fileno(), msvcrt.LK_NBLCK, 1)
                    msvcrt.locking(file.fileno(), msvcrt.LK_UNLCK, 1)
                else:
                    import fcntl
                    fcntl.flock(file, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except OSError:
                return True
    return False


def replaced(crate: Path) -> list[Path]:
    """The unit directories of `crate` that a later build made superfluous."""
    builds: dict[tuple, list[tuple[float, Path]]] = {}
    for print_ in crate.glob("*/fingerprint/*.json"):
        try:
            facts = json.loads(print_.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        key = (print_.name, *(str(facts.get(name)) for name in SAME))
        builds.setdefault(key, []).append((print_.stat().st_mtime, print_.parent.parent))
    return [unit for same in builds.values() for at, unit in same if at < max(same)[0] - HOUR]


def size(path) -> int:
    total = 0
    with os.scandir(path) as entries:
        for entry in entries:
            if entry.is_dir(follow_symlinks=False):
                total += size(entry.path)
            else:
                total += entry.stat(follow_symlinks=False).st_size
    return total


def prune(target: Path, ours: set[str], limit: float | None) -> str | None:
    """Deletes; what it did, in a line, if anything."""
    profiles = [d.parent for pattern in ("*/build", "*/*/build") for d in target.glob(pattern) if not held(d.parent)]
    old = [unit for p in profiles for crate in (p / "build").iterdir() if crate.name in ours for unit in replaced(crate)]
    day = time.time() - 24 * HOUR
    old += [d for p in profiles for d in p.glob("incremental/*") if d.stat().st_mtime < day]
    freed = sum(size(d) for d in old)
    for d in old:
        shutil.rmtree(d, ignore_errors=True)
    said = [f"{freed / 1e9:.1f} GB of old builds deleted"] if old else []
    if limit is not None and profiles and (left := sum(map(size, profiles)) / 1e9) > limit:
        for p in profiles:
            shutil.rmtree(p, ignore_errors=True)
        said.append(f"{left:.0f} GB were left, over {limit:g}: every build deleted, the next one is cold")
    return "; ".join(said) or None


def selftest() -> None:
    with tempfile.TemporaryDirectory() as tmp:
        target, now = Path(tmp), time.time()

        def unit(crate: str, name: str, age: float, **facts) -> Path:
            d = target / "debug/build" / crate / f"{name}-{age:g}-{len(facts)}"
            (d / "fingerprint").mkdir(parents=True)
            file = d / "fingerprint" / f"{name}.json"
            file.write_text(json.dumps({"features": "[]", "deps": [age], **facts}))
            os.utime(file, (now - age * HOUR,) * 2)
            return d

        gone = [unit("app", "lib", 30), unit("app", "lib", 2)]
        kept = [unit("app", "lib", 0), unit("app", "lib", 0.5), unit("app", "lib", 40, features="[x]"),
                unit("app", "test-ui", 50), unit("serde", "lib", 90), unit("serde", "lib", 1)]
        for name, age, into in (("app-1", 30, gone), ("app-2", 2, kept)):
            d = target / "debug/incremental" / name
            d.mkdir(parents=True)
            os.utime(d, (now - age * HOUR,) * 2)
            into.append(d)
        assert prune(target, {"app"}, 1), "it says what it deleted"
        assert not any(d.exists() for d in gone), "what a later build replaced goes"
        assert all(d.exists() for d in kept), "what may be used again stays"
        assert prune(target, {"app"}, 1) is None, "nothing is left to do"
        if os.name != "nt":
            import fcntl
            lock = open(target / "debug/.cargo-lock", "wb")
            fcntl.flock(lock, fcntl.LOCK_EX)
            assert prune(target, {"app"}, 0) is None and kept[0].exists(), "not under a running build"
            lock.close()
        assert prune(target, {"app"}, 0) and not (target / "debug").exists(), "over the limit everything goes"
    print("target-prune selftest: ok")


def main() -> None:
    args = sys.argv[1:]
    if args == ["--selftest"]:
        return selftest()
    limit = None
    if args[:1] == ["--limit"]:
        limit, args = float(args[1]), args[2:]
    root = Path(__file__).resolve().parent.parent
    target = Path(args[0]) if args else root / "target"
    ours = {p.name for p in (root / "crates").iterdir()}
    if target.is_dir() and (said := prune(target, ours, limit)):
        print(f"target-prune: {target}: {said}", file=sys.stderr)


if __name__ == "__main__":
    main()
