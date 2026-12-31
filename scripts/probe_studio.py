#!/usr/bin/env python3
"""probe_studio.py — run `cargo check` on a Rusty crate and summarize its errors compactly.

Pure Python standard library; no third-party dependencies. Designed to be re-run against any
crate directory (Studio checkouts included) without leaving artifacts behind except the JSON
rows file you ask for.

Usage:
    python3 scripts/probe_studio.py --crate /path/to/crate --out rows.json [--timeout 240]
                                    [--target-dir /tmp/rusty-probe-target]

What it does:
  * runs `cargo check --message-format=json --quiet` with cwd=<crate> in a new session so a
    timeout can kill the whole process group cleanly (`os.killpg`, SIGKILL);
  * parses rustc's compiler-message JSON rows (malformed/non-JSON lines are skipped, never
    fatal), keeps only diagnostics with level == "error", deduplicates by
    (code, message, file, line), and derives a module label from paths containing
    `src/modules/...`;
  * writes `[[module, code, message, file, line], ...]` to --out (atomically via temp file +
    rename) and prints per-error-code counts to stdout.

Self-test the parser without running cargo:
    python3 - <<'EOF'
    import sys; sys.path.insert(0, "scripts")
    from probe_studio import parse_line, extract_error_rows
    line = '{"reason":"compiler-message","package_id":"x","message":{"level":"error","code":{"code":"E0308"},"message":"mismatched types","rendered":"error[E0308]: mismatched types\\n  --> src/modules/foo.rs:10:5\\n   |\\n"}}'
    row = extract_error_rows(__import__("json").loads(line), "/crate")
    print(row)
    EOF

Exit codes: 0 = probe completed (possibly with errors found or partial output on timeout —
check stderr for the truncation warning), 2 = bad arguments / unreadable crate directory.
"""

from __future__ import annotations

import argparse
import collections
import json
import os
import signal
import subprocess
import sys
import tempfile
import threading
import time


# ---------------------------------------------------------------------------
# Parsing helpers (pure functions, unit-testable without cargo)
# ---------------------------------------------------------------------------

MODULE_MARKER = "src/modules/"


def _span_file_and_line(msg: dict) -> tuple[str | None, int | None]:
    """Best-effort (file, 1-based line) for a rustc diagnostic message object.

    rustc's JSON spans do not always carry file names, but the human-readable `rendered` text
    always contains a `--> path:line:col` arrow. Prefer explicit span fields when present.
    """
    spans = msg.get("spans")
    if isinstance(spans, list):
        ordered = [s for s in spans if isinstance(s, dict) and s.get("is_primary")]
        ordered += [s for s in spans if isinstance(s, dict)]
        for span in ordered:
            file_name = span.get("file_name") or span.get("filename")
            line = span.get("line")
            if isinstance(file_name, str) and isinstance(line, int):
                return file_name, line
    rendered = msg.get("rendered")
    if isinstance(rendered, str):
        # e.g. "error[E0308]: mismatched types\n  --> src/modules/foo.rs:10:5\n   |\n"
        for raw in rendered.splitlines():
            stripped = raw.strip()
            if not stripped.startswith("-->"):
                continue
            target = stripped[3:].strip()
            parts = target.split(":")
            if len(parts) >= 3 and parts[-1].strip().isdigit():
                try:
                    return ":".join(parts[:-2]), int(parts[-2])
                except ValueError:
                    pass
            if len(parts) == 2 and parts[1].strip().isdigit():
                try:
                    return parts[0], int(parts[1])
                except ValueError:
                    pass
            if parts:
                return parts[0], None
    return None, None


def extract_error_rows(parsed: object, crate_dir: str) -> list[list]:
    """Convert one parsed cargo/rustc JSON object into a normalized error row, or [] if none.

    Handles cargo's wrapped shape (``{"reason": "compiler-message", ..., "$message": {"message":
    {...diagnostic...}}}``) and bare rustc diagnostics (``level``/``code`` at top level).
    Non-error levels and non-dict inputs yield [].
    """
    if not isinstance(parsed, dict):
        return []
    candidates: list[dict] = []
    inner = parsed.get("$message")
    if isinstance(inner, dict):
        nested = inner.get("message")
        if isinstance(nested, dict):
            candidates.append(nested)
        candidates.append(inner)
    top_message = parsed.get("message")
    if isinstance(top_message, dict):
        candidates.append(top_message)
    candidates.append(parsed)

    for msg in candidates:
        if msg.get("level") != "error":
            continue
        code_obj = msg.get("code")
        if isinstance(code_obj, dict):
            code = code_obj.get("code")
        elif isinstance(code_obj, str):
            code = code_obj
        else:
            code = None
        if not isinstance(code, str):
            code = "?"
        message_text = msg.get("message")
        if not isinstance(message_text, str):
            message_text = ""
        file_path, line_no = _span_file_and_line(msg)
        module = module_label(file_path, crate_dir)
        return [[module, code, message_text, file_path or "?", line_no or 0]]
    return []


def module_label(file_path: str | None, crate_dir: str) -> str:
    """Relative module label; paths under `<crate>/src/modules/...` get the modules-relative form."""
    if not file_path:
        return "?"
    norm = file_path.replace("\\", "/")
    idx = norm.find(MODULE_MARKER)
    if idx >= 0:
        return norm[idx:]
    try:
        rel = os.path.relpath(file_path, crate_dir)
        if not rel.startswith(".."):
            return rel.replace("\\", "/")
    except ValueError:
        pass
    return os.path.basename(norm)


def dedupe_rows(rows: list[list]) -> list[list]:
    """Deduplicate by (code, message, file, line), preserving first-seen order."""
    seen: set[tuple] = set()
    out: list[list] = []
    for row in rows:
        key = (row[1], row[2], row[3], row[4])
        if key in seen:
            continue
        seen.add(key)
        out.append(row)
    return out


def parse_line(raw: str, crate_dir: str) -> tuple[list[list], bool]:
    """Parse one stdout line of `cargo check --message-format=json`.

    Returns (rows_for_this_line, was_json). Non-JSON lines (progress notes, stray output) are
    handled gracefully: ([] , False).
    """
    raw = raw.strip()
    if not raw:
        return [], False
    try:
        parsed = json.loads(raw)
    except (json.JSONDecodeError, ValueError):
        return [], False
    return extract_error_rows(parsed, crate_dir), True


# ---------------------------------------------------------------------------
# cargo runner
# ---------------------------------------------------------------------------


def run_cargo_check(crate_dir: str, timeout_s: float, target_dir: str | None) -> tuple[list[list], bool, int | None]:
    """Run cargo check and collect deduplicated error rows.

    Returns (rows, truncated, returncode). On timeout the whole process group is killed and
    `truncated` is True (rows collected so far are still returned).
    """
    cmd = ["cargo", "check", "--message-format=json", "--quiet"]
    if target_dir:
        cmd += ["--target-dir", target_dir]

    proc = subprocess.Popen(
        cmd,
        cwd=crate_dir,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        bufsize=1,
        start_new_session=True,  # own process group => clean killpg on timeout
    )
    assert proc.stdout is not None and proc.stderr is not None

    deadline = time.monotonic() + timeout_s
    truncated = False
    finished = threading.Event()
    watchdog_killed = threading.Event()

    def watchdog() -> None:
        while not finished.wait(0.5):
            if time.monotonic() > deadline:
                watchdog_killed.set()
                try:
                    os.killpg(os.getpgid(proc.pid), signal.SIGKILL)
                except (ProcessLookupError, PermissionError):
                    try:
                        proc.kill()
                    except Exception:
                        pass
                return

    wd = threading.Thread(target=watchdog, daemon=True)
    wd.start()

    rows: list[list] = []
    stderr_chunks: list[str] = []

    def drain_stderr() -> None:
        try:
            chunk = proc.stderr.read()
            if chunk:
                stderr_chunks.append(chunk)
        except Exception:
            pass

    err_thread = threading.Thread(target=drain_stderr, daemon=True)
    err_thread.start()

    try:
        for raw_line in proc.stdout:
            line_rows, _was_json = parse_line(raw_line, crate_dir)
            rows.extend(line_rows)
            if time.monotonic() > deadline:
                truncated = True
                break
    finally:
        finished.set()
        try:
            proc.stdout.close()
        except Exception:
            pass
        try:
            rc = proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            try:
                os.killpg(os.getpgid(proc.pid), signal.SIGKILL)
            except (ProcessLookupError, PermissionError):
                pass
            rc = proc.wait(timeout=10)
        err_thread.join(timeout=5)
        wd.join(timeout=2)

    if watchdog_killed.is_set():
        # The read loop ended because the process group was killed at the deadline.
        truncated = True
    if truncated:
        print(
            f"WARNING: cargo check exceeded {timeout_s:g}s; killed process group; "
            f"returning {len(rows)} error rows collected so far.",
            file=sys.stderr,
        )
    if stderr_chunks and "".join(stderr_chunks).strip():
        preview = "".join(stderr_chunks).strip()[:2000]
        print(f"cargo stderr (first 2000 chars):\n{preview}", file=sys.stderr)
    return rows, truncated, rc


# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(
        description="Run cargo check on a crate and write deduplicated error rows as JSON.",
    )
    ap.add_argument("--crate", required=True, help="crate directory to cargo-check (read-only)")
    ap.add_argument("--out", required=True, help="output JSON rows file ([[module, code, message, file, line], ...])")
    ap.add_argument("--timeout", type=float, default=240.0, help="seconds before killing the cargo process group (default 240)")
    ap.add_argument("--target-dir", default=None, help="optional cargo target directory (keeps crate tree untouched)")
    args = ap.parse_args(argv)

    crate_dir = os.path.abspath(args.crate)
    if not os.path.isdir(crate_dir):
        print(f"error: --crate {args.crate} is not a directory", file=sys.stderr)
        return 2

    t0 = time.monotonic()
    rows, truncated, rc = run_cargo_check(crate_dir, args.timeout, args.target_dir)
    elapsed = time.monotonic() - t0

    deduped = dedupe_rows(rows)

    out_path = os.path.abspath(args.out)
    out_dir = os.path.dirname(out_path) or "."
    fd, tmp_path = tempfile.mkstemp(prefix=".probe_rows_", dir=out_dir, suffix=".tmp")
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            json.dump(deduped, fh)
        os.replace(tmp_path, out_path)
    except BaseException:
        try:
            os.unlink(tmp_path)
        except OSError:
            pass
        raise

    counts: collections.Counter[str] = collections.Counter(r[1] for r in deduped)
    print(f"probe complete in {elapsed:.1f}s (exit={rc}, truncated={truncated})")
    print(f"wrote {len(deduped)} deduplicated error rows to {out_path}")
    if counts:
        print("errors by code:")
        for code, n in sorted(counts.items(), key=lambda kv: (-kv[1], kv[0])):
            print(f"  {code}: {n}")
    else:
        print("no rustc errors found (or none collected before timeout)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
