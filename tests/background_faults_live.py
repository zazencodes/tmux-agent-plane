#!/usr/bin/env python3
"""Completed-job warnings expire without more work; private tmux/native Pi, no models.

python3 tests/background_faults_live.py target/debug/tmux-agent-plane
"""
import hashlib
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = Path(tempfile.mkdtemp(prefix="tap-fault-", dir="/tmp"))
BINARY = Path(sys.argv[1]).resolve()
BIN = ROOT / "bin"
STATE = ROOT / "s/tmux-agent-plane"
CONFIG = ROOT / "config/tmux-agent-plane/config.json"
for directory in [BIN, STATE / "pi", CONFIG.parent, ROOT / "home"]:
    directory.mkdir(parents=True, exist_ok=True)
ENV = dict(os.environ, HOME=str(ROOT / "home"), XDG_STATE_HOME=str(ROOT / "s"),
           XDG_CONFIG_HOME=str(ROOT / "config"), PLANE_NAV_ROOT=str(ROOT),
           CLAUDE_CONFIG_DIR=str(ROOT / "claude"), GROK_HOME=str(ROOT / "grok"),
           GROK_LEADER_SOCKET=str(ROOT / "absent.sock"),
           PATH=str(BIN) + os.pathsep + os.environ["PATH"])
for key in ["TMUX", "TMUX_PANE", "CODEX_THREAD_ID", "CODEX_SESSION_ID"]:
    ENV.pop(key, None)
TMUX = shutil.which("tmux")
assert TMUX
wrapper = BIN / "tmux"
wrapper.write_text("#!/bin/sh\nexec " + shlex.quote(TMUX) + " -S " +
                   shlex.quote(str(ROOT / "t.sock")) + ' "$@"\n')
wrapper.chmod(0o755)
(BIN / "tmux-agent-plane").symlink_to(BINARY)
subprocess.run(["cc", "-Wall", "-Wextra", "-Werror",
                str(Path(__file__).parent / "fixtures/sidebar/agent.c"),
                "-o", str(BIN / "pi")], check=True)
# No background model executable is reachable from this configuration.
namer = BIN / "namer"
namer.write_text("#!/bin/sh\necho called >> " + shlex.quote(str(ROOT / "calls")) +
                 "\necho fixture-failed >&2\nexit 7\n")
namer.chmod(0o755)
settings = {"enabled": True, "command": [str(namer), "{prompt}"], "output": "text"}
CONFIG.write_text(json.dumps({"auto_name": settings}))


def run(*args):
    return subprocess.run(args, env=ENV, text=True, capture_output=True,
                          check=True, timeout=20).stdout.strip()


def plane(*args):
    return run(str(BINARY), *args)


def status():
    return run(str(wrapper), "show-options", "-gv", "@agent_plane_status")


def wait(label, predicate, timeout=15):
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        try:
            if predicate():
                return
        except (FileNotFoundError, json.JSONDecodeError):
            pass
        time.sleep(0.1)
    raise AssertionError(f"{label}; evidence {ROOT}")


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest() if path.exists() else None


real_settings = Path.home() / ".gemini/antigravity-cli/settings.json"
before = digest(real_settings)
agent = None
try:
    run(str(wrapper), "-f", "/dev/null", "new-session", "-d", "-s", "scratch", "/bin/sh")
    run(str(wrapper), "set-option", "-g", "default-shell", "/bin/sh")
    plane("daemon", "start")
    wait("index", lambda: (STATE / "agents.json").exists())
    # An explicit assignment keeps the live agent ineligible for naming.
    agent = "keep-name"
    plane("spawn", "pi", "--in", "window", "--session", "scratch",
          "--cwd", str(ROOT), "--name", agent)
    plane("daemon", "stop")
    ledger = STATE / "auto-name.json"
    ledger.write_text(json.dumps({"attempts": {"interrupted-job": "started"},
                                  "command": settings}))
    index = json.loads((STATE / "agents.json").read_text())
    index["cleanup"] = {"workspace": "main", "running": True, "failed": False,
                        "message": "cleaning up…", "updated_at": 0}
    (STATE / "agents.json").write_text(json.dumps(index))
    plane("daemon", "start")
    wait("interrupted jobs visible", lambda: "auto-name:worker" in status() and "cleanup" in status())
    wait("interruption acknowledged durably", lambda: json.loads(ledger.read_text())["attempts"]["interrupted-job"] == "interrupted")
    # This is the regression: no later job succeeds, and no person dismisses anything.
    wait("completed-job warnings expire", lambda: "degraded" not in status(), timeout=65)
    assert not (ROOT / "calls").exists()
    log = (STATE / "daemon.log").read_text()
    assert "[auto-name:worker] ERROR: naming was interrupted" in log
    assert "[auto-name:worker] recovered" in log and "[cleanup] recovered" in log
    assert json.loads((STATE / "agents.json").read_text())["cleanup"]["failed"]
    # Another restart must not revive either expired warning.
    plane("daemon", "restart")
    wait("restarted index", lambda: json.loads((STATE / "agents.json").read_text())["updated_at"] > index["updated_at"])
    time.sleep(3)
    assert "degraded" not in status(), status()
    assert not (ROOT / "calls").exists()
    print(f"PASS: warnings expired, history retained, restart stayed clear, zero model calls; {ROOT}")
finally:
    try:
        if agent:
            plane("kill", agent)
    finally:
        try:
            plane("daemon", "stop")
        finally:
            subprocess.run([str(wrapper), "kill-server"], env=ENV, capture_output=True)
            assert digest(real_settings) == before, "real Antigravity settings changed"
