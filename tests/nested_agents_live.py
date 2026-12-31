#!/usr/bin/env python3
"""Nested Codex tools keep Antigravity and unrelated agents visible; no model calls.

python3 tests/nested_agents_live.py target/debug/tmux-agent-plane
Uses a private tmux server, HOME and native-format fixture records.
"""
import hashlib
import json
import os
from pathlib import Path
import shlex
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time

REPO = Path(__file__).resolve().parents[1]
BINARY = Path(sys.argv[1]).resolve()
ROOT = Path(tempfile.mkdtemp(prefix="tap-nest-", dir="/tmp")).resolve()
BIN, HOME = ROOT / "bin", ROOT / "home"
DATA = HOME / ".gemini/antigravity-cli"
STATE = ROOT / "s/tmux-agent-plane"
TMUX = shutil.which("tmux")
assert TMUX and BINARY.exists()
print(f"Evidence: {ROOT}", flush=True)
for directory in [BIN, HOME, DATA / "presence", DATA / "conversations", ROOT / "config"]:
    directory.mkdir(parents=True, exist_ok=True)
ENV = dict(os.environ, HOME=str(HOME), CODEX_HOME=str(HOME / ".codex"),
           CLAUDE_CONFIG_DIR=str(HOME / ".claude"), GROK_HOME=str(HOME / ".grok"),
           GROK_LEADER_SOCKET=str(ROOT / "absent.sock"), XDG_STATE_HOME=str(ROOT / "s"),
           XDG_CONFIG_HOME=str(ROOT / "config"), PLANE_NESTED_ROOT=str(ROOT),
           PATH=str(BIN) + os.pathsep + os.environ["PATH"])
ENV.pop("TMUX", None)
for name, body in {
    "tmux": "exec " + shlex.quote(TMUX) + " -S " + shlex.quote(str(ROOT / "t.sock")) + ' "$@"',
    "osascript": "exit 0",
    "notify-send": "exit 0",
}.items():
    path = BIN / name
    path.write_text("#!/bin/sh\n" + body + "\n")
    path.chmod(0o755)
subprocess.run(["cc", "-Wall", "-Wextra", "-Werror",
                str(REPO / "tests/fixtures/daemon/nested.c"), "-o", str(BIN / "agy")], check=True)
shutil.copy2(BIN / "agy", BIN / "codex")
(DATA / "settings.json").write_text(json.dumps({"trustedWorkspaces": [str(ROOT)]}))
IDS = ["11111111-1111-4111-8111-111111111111", "22222222-2222-4222-8222-222222222222"]
with sqlite3.connect(DATA / "conversation_summaries.db") as db:
    db.execute("CREATE TABLE conversation_summaries (conversation_id TEXT, status TEXT, "
               "title TEXT, not_fully_idle INTEGER, project_id TEXT)")
    for session_id in IDS:
        db.execute("INSERT INTO conversation_summaries VALUES (?, ?, ?, 0, ?)",
                   [session_id, "CASCADE_RUN_STATUS_IDLE", "Fixture Antigravity", "default-cli-project"])
for session_id in IDS:
    with sqlite3.connect(DATA / "conversations" / f"{session_id}.db") as db:
        db.execute("CREATE TABLE steps (idx INTEGER, step_type INTEGER, status INTEGER, step_payload BLOB)")


def run(*args):
    return subprocess.run(args, env=ENV, text=True, capture_output=True, check=True, timeout=25).stdout.strip()


def plane(*args):
    return run(str(BINARY), *args)


def wait(label, predicate):
    until = time.monotonic() + 15
    while time.monotonic() < until:
        try:
            result = predicate()
            if result:
                return result
        except (FileNotFoundError, json.JSONDecodeError):
            pass
        time.sleep(0.1)
    raise AssertionError(f"{label}; evidence {ROOT}")


def snapshot():
    return json.loads((STATE / "agents.json").read_text())


def rows():
    return {a["name"]: a for a in snapshot()["agents"]}


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest() if path.exists() else None


real_settings = Path.home() / ".gemini/antigravity-cli/settings.json"
settings_before = digest(real_settings)
names = []
try:
    # Raw tmux creates only the isolated shell/server; agent actions use the CLI.
    run(str(BIN / "tmux"), "-f", "/dev/null", "new-session", "-d", "-s", "scratch", "/bin/sh")
    run(str(BIN / "tmux"), "set-option", "-g", "default-shell", "/bin/sh")
    plane("daemon", "start")
    wait("initial index", lambda: (STATE / "agents.json").exists())
    for kind, name in [("agy", "owner-one"), ("agy", "owner-two"),
                       ("codex", "codex-one"), ("codex", "codex-two")]:
        plane("spawn", kind, name, "--in", "window", "--session", "scratch",
              "--cwd", str(ROOT), "--name", name)
        names.append(name)
    wait("four agents", lambda: len(rows()) == 4)
    baseline = rows()
    (ROOT / "baseline.json").write_text(json.dumps(snapshot(), indent=2))
    ticks = []
    for cycle in range(3):
        trigger = ROOT / "owner-one.child"
        marker = ROOT / "owner-one.pid"
        trigger.touch()
        wait("helper PID", marker.exists)
        pid = int(marker.read_text())
        wait("helper exec", lambda: run("ps", "-p", str(pid), "-o", "comm=").rsplit("/", 1)[-1] == "codex")
        previous_tick = snapshot()["updated_at"]
        for _ in range(3):
            index = wait("fresh nested scan", lambda: (s if (s := snapshot())["updated_at"] > previous_tick else None))
            previous_tick = index["updated_at"]
            current = {a["name"]: a for a in index["agents"]}
            assert set(current) == set(baseline), current
            for name, before in baseline.items():
                for field in ["kind", "process_id", "pane", "session_id", "completions", "state_since"]:
                    assert current[name][field] == before[field], (name, field, current[name], before)
            assert all(a["process_id"] != pid for a in current.values())
            status = run(str(BIN / "tmux"), "show-option", "-gqv", "@agent_plane_status")
            assert "degraded" not in status, status
            ticks.append(index["updated_at"])
        trigger.unlink()
        wait("helper exit", lambda: not marker.exists())
        wait("post-helper scan", lambda: snapshot()["updated_at"] > previous_tick)
        assert set(rows()) == set(baseline)
        print(f"PASS nested tool cycle {cycle + 1}: four stable agents, no conflict or counter reset", flush=True)
    assert "ambiguous agent identity" not in (STATE / "daemon.log").read_text()
    (ROOT / "result.json").write_text(json.dumps({"ticks": ticks, "agents": rows()}, indent=2))
    print("PASS native Antigravity presence/SQLite + live Codex process tree; zero model requests", flush=True)
finally:
    try:
        for name in reversed(names):
            subprocess.run([str(BINARY), "kill", name], env=ENV, capture_output=True, timeout=15)
    finally:
        try:
            subprocess.run([str(BINARY), "daemon", "stop"], env=ENV, capture_output=True, timeout=15)
        finally:
            subprocess.run([str(BIN / "tmux"), "kill-server"], env=ENV, capture_output=True, timeout=15)
            assert digest(real_settings) == settings_before, "real Antigravity settings changed"
