#!/usr/bin/env python3
"""Exercise the OpenCode 2.5.1 TUI publisher with a local model and private tmux server.

Run after cargo build:
  python3 extensions/opencode-v2/test-live.py --binary target/debug/tmux-agent-plane
Artifacts remain under the printed /tmp path. No user configuration is changed.
"""

import argparse
import base64
import json
import os
from pathlib import Path
import shlex
import select
import shutil
import subprocess
import tempfile
import threading
import time
from urllib.parse import urlencode
from urllib.request import Request, urlopen
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", default="target/debug/tmux-agent-plane")
    args = parser.parse_args()
    binary = Path(args.binary).resolve()
    repo = Path(__file__).resolve().parents[2]
    tmux = shutil.which("tmux")
    if not tmux or not shutil.which("opencode"):
        raise RuntimeError("tmux and OpenCode 2.5.1 must be installed")
    run = Path(tempfile.mkdtemp(prefix="oc-v2-", dir="/tmp"))
    print(f"Artifacts: {run}", flush=True)
    env = {
        key: value
        for key, value in os.environ.items()
        if key in ("PATH", "TERM", "LANG", "LC_ALL", "USER", "TMPDIR")
    }
    for kind in ("STATE", "CONFIG", "DATA", "CACHE"):
        env[f"XDG_{kind}_HOME"] = str(run / kind.lower())
    (run / "home").mkdir()
    env["HOME"] = str(run / "home")
    shim = run / "bin"
    shim.mkdir()
    (shim / "tmux").write_text(
        f'#!/bin/sh\nexec {shlex.quote(tmux)} -L {shlex.quote(run.name)} "$@"\n'
    )
    for command in ("osascript", "notify-send"):
        (shim / command).write_text("#!/bin/sh\nexit 0\n")
    for path in shim.iterdir():
        path.chmod(0o755)
    env["PATH"] = f"{shim}:{env['PATH']}"
    scratch = run / "scratch"
    scratch.mkdir()
    config = run / "config/opencode"
    (config / "plugins").mkdir(parents=True)
    (config / "plugins/tmux-agent-plane").symlink_to(
        repo / "extensions/opencode-v2", target_is_directory=True
    )
    (config / "cli.json").write_text(
        json.dumps({"plugins": ["./plugins/tmux-agent-plane"]})
    )

    class Model(BaseHTTPRequestHandler):
        def do_POST(self):
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            with (run / "model-requests.jsonl").open("a") as log:
                log.write(json.dumps(body) + "\n")
            messages = body.get("messages", [])
            last = next((m for m in reversed(messages) if m.get("role") == "user"), {})
            text = str(last.get("content", ""))
            tools = {item["function"]["name"] for item in body.get("tools", [])}
            tool = None
            if messages and messages[-1].get("role") != "tool":
                if "fixture-shell" in text and "shell" in tools:
                    tool = (
                        "shell",
                        {
                            "command": "printf plane-ok",
                            "description": "Print a fixture marker",
                        },
                    )
                if "fixture-question" in text and "question" in tools:
                    tool = (
                        "question",
                        {
                            "questions": [
                                {
                                    "header": "Fixture",
                                    "question": "Which fixture?",
                                    "options": [
                                        {
                                            "label": "One",
                                            "description": "First fixture",
                                        },
                                        {
                                            "label": "Two",
                                            "description": "Second fixture",
                                        },
                                    ],
                                }
                            ]
                        },
                    )
            if "fixture-slow" in text and tools:
                time.sleep(3)
            self.send_response(200)
            if body.get("stream"):
                self.send_header("Content-Type", "text/event-stream")
                self.end_headers()
                delta = {"role": "assistant", "content": "Fixture complete."}
                if tool:
                    delta = {
                        "role": "assistant",
                        "tool_calls": [
                            {
                                "index": 0,
                                "id": "call_fixture",
                                "type": "function",
                                "function": {
                                    "name": tool[0],
                                    "arguments": json.dumps(tool[1]),
                                },
                            }
                        ],
                    }
                for data, reason in [
                    (delta, None),
                    ({}, "tool_calls" if tool else "stop"),
                ]:
                    chunk = {
                        "id": "chat_fixture",
                        "object": "chat.completion.chunk",
                        "created": int(time.time()),
                        "model": "test",
                        "choices": [
                            {"index": 0, "delta": data, "finish_reason": reason}
                        ],
                    }
                    self.wfile.write(("data: " + json.dumps(chunk) + "\n\n").encode())
                    self.wfile.flush()
                self.wfile.write(b"data: [DONE]\n\n")
            else:
                self.send_header("Content-Type", "application/json")
                self.end_headers()
                self.wfile.write(
                    json.dumps(
                        {
                            "id": "chat_fixture",
                            "object": "chat.completion",
                            "created": int(time.time()),
                            "model": "test",
                            "choices": [
                                {
                                    "index": 0,
                                    "message": {
                                        "role": "assistant",
                                        "content": "Fixture title",
                                    },
                                    "finish_reason": "stop",
                                }
                            ],
                            "usage": {
                                "prompt_tokens": 1,
                                "completion_tokens": 1,
                                "total_tokens": 2,
                            },
                        }
                    ).encode()
                )

        def log_message(self, *_):
            pass

    model = ThreadingHTTPServer(("127.0.0.1", 0), Model)
    threading.Thread(target=model.serve_forever, daemon=True).start()
    (config / "opencode.json").write_text(
        json.dumps(
            {
                "$schema": "https://opencode.ai/config.json",
                "model": "plane/test",
                "policies": [
                    {"action": "provider.use", "resource": "*", "effect": "deny"},
                    {"action": "provider.use", "resource": "plane", "effect": "allow"},
                ],
                "permissions": [
                    {"action": "execute", "resource": "*", "effect": "deny"},
                    {"action": "shell", "resource": "*", "effect": "ask"},
                ],
                "providers": {
                    "plane": {
                        "package": "@opencode/ai/providers/openai-compatible",
                        "name": "Plane fixture",
                        "settings": {
                            "baseURL": f"http://127.0.0.1:{model.server_port}/v1",
                            "apiKey": "test",
                        },
                        "models": {
                            "test": {
                                "name": "Test",
                                "capabilities": {"tools": True},
                                "limit": {"context": 100000, "output": 4096},
                            }
                        },
                    }
                },
            }
        )
    )
    env["OPENCODE_PASSWORD"] = "fixture"
    daemon = client = server = None
    started = False
    names = set()

    def plane(*arguments, check=True):
        result = subprocess.run(
            [str(binary), *arguments],
            env=env,
            text=True,
            capture_output=True,
            timeout=60,
        )
        if check and result.returncode:
            raise RuntimeError(f"plane {' '.join(arguments)}: {result.stderr}")
        return result.stdout

    def agents():
        return json.loads(plane("list", "--json"))

    def until(predicate, description, timeout=30):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if predicate():
                return
            if daemon and daemon.poll() is not None:
                raise RuntimeError(f"daemon exited: {(run / 'daemon.log').read_text()}")
            time.sleep(0.1)
        raise RuntimeError(f"timed out: {description}")

    def agent(name):
        return next((a for a in agents() if a["name"] == name), None)

    def settled(name, count):
        until(
            lambda: (
                (a := agent(name))
                and a["completions"] == count
                and a["state"] in ("done", "idle")
            ),
            f"{name} completion {count}",
        )

    def api(path, body=None):
        headers = {
            "Authorization": "Basic " + base64.b64encode(b"opencode:fixture").decode(),
            "Content-Type": "application/json",
        }
        request = Request(
            url + path,
            data=json.dumps(body).encode() if body is not None else None,
            headers=headers,
        )
        with urlopen(request, timeout=20) as response:
            return json.load(response)

    try:
        with (run / "server.log").open("w") as log:
            server = subprocess.Popen(
                [shutil.which("opencode"), "serve", "--stdio", "--port", "0"],
                cwd=scratch,
                env=env,
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=log,
                text=True,
            )
        if not select.select([server.stdout], [], [], 20)[0]:
            raise RuntimeError("private OpenCode server did not start")
        url = json.loads(server.stdout.readline())["url"]
        location_query = "?" + urlencode({"location[directory]": str(scratch)})
        api("/api/model" + location_query)
        subprocess.run(
            [
                tmux,
                "-L",
                run.name,
                "-f",
                "/dev/null",
                "new-session",
                "-d",
                "-s",
                "research",
                "-c",
                str(scratch),
            ],
            env=env,
            check=True,
        )
        started = True
        for option in ("default-shell", "default-command"):
            subprocess.run(
                [tmux, "-L", run.name, "set-option", "-g", option, "/bin/sh"],
                env=env,
                check=True,
            )
        with (run / "daemon.log").open("w") as log:
            daemon = subprocess.Popen(
                [str(binary), "daemon", "serve"],
                env=env,
                stdout=log,
                stderr=subprocess.STDOUT,
            )
        until(
            lambda: (run / "state/tmux-agent-plane/agents.json").exists(),
            "daemon startup",
        )
        for name in ("oc-fast", "oc-second"):
            # Pin the fixture model before the TUI hydrates its model selection.
            session = api(
                "/api/session",
                {
                    "location": {"directory": str(scratch)},
                    "model": {"providerID": "plane", "id": "test"},
                },
            )["data"]
            names.add(name)
            print(
                plane(
                    "spawn",
                    "opencode",
                    "fixture-fast",
                    "--in",
                    "window",
                    "--cwd",
                    str(scratch),
                    "--name",
                    name,
                    "--wait",
                    "--timeout",
                    "40",
                    "--",
                    "--server",
                    url,
                    "--session",
                    session["id"],
                ),
                end="",
                flush=True,
            )
            settled(name, 1)
        first, second = agent("oc-fast"), agent("oc-second")
        assert first["cwd"] == second["cwd"]
        assert (
            first["pane"] != second["pane"]
            and first["session_id"] != second["session_id"]
        )
        snapshots = [
            json.loads(p.read_text())
            for p in (run / "state/tmux-agent-plane/opencode").glob("*.json")
        ]
        assert len({p["pid"] for p in snapshots}) == 2
        print("PASS: two panes, same cwd, distinct PID/pane/native session", flush=True)
        count = 1
        for _ in range(3):
            print(
                plane("send", "oc-fast", "fixture-fast", "--wait", "--timeout", "20"),
                end="",
                flush=True,
            )
            count += 1
            settled("oc-fast", count)
        plane("send", "oc-fast", "fixture-slow")
        until(lambda: agent("oc-fast")["state"] == "working", "live working")
        print(plane("wait", "oc-fast", "--timeout", "20"), end="", flush=True)
        count += 1
        settled("oc-fast", count)
        for prompt, detail in [
            ("fixture-shell", "permission: shell"),
            ("fixture-question", "question: Which fixture?"),
        ]:
            print(
                plane("send", "oc-fast", prompt, "--wait", "--timeout", "20"),
                end="",
                flush=True,
            )
            assert (
                agent("oc-fast")["state"] == "blocked"
                and agent("oc-fast")["detail"] == detail
            )
            plane("keys", "oc-fast", "Enter")
            count += 1
            settled("oc-fast", count)
        print(
            "PASS: working, permission, form, idle/done and both wait modes", flush=True
        )
        with (run / "control-client.log").open("w") as log:
            client = subprocess.Popen(
                [tmux, "-L", run.name, "-C", "attach-session", "-t", "research"],
                env=env,
                stdin=subprocess.PIPE,
                stdout=log,
                stderr=subprocess.STDOUT,
            )
        until(
            lambda: subprocess.run(
                [tmux, "-L", run.name, "list-clients"], env=env, capture_output=True
            ).stdout.strip(),
            "control client attach",
        )
        plane("focus", "oc-fast")
        until(
            lambda: agent("oc-fast")["state"] == "idle" and agent("oc-fast")["visible"],
            "viewed idle",
        )
        assert agent("oc-fast")["completions"] == count
        print(
            "PASS: unseen done becomes viewed idle without changing user screens",
            flush=True,
        )
        plane("kill", "oc-second")
        until(lambda: agent("oc-second") is None, "exit removes detection")
        names.remove("oc-second")
        print("PASS: exit removes detection", flush=True)
    except Exception:
        for name in names:
            (run / f"{name}-screen.txt").write_text(
                plane("read", name, "--lines", "100", check=False)
            )
        raise
    finally:
        if started:
            for name in names:
                plane("kill", name, check=False)
        if client:
            client.terminate()
            client.wait(timeout=5)
        if daemon:
            daemon.terminate()
            daemon.wait(timeout=5)
        if server:
            server.stdin.close()
            server.wait(timeout=10)
        if started:
            subprocess.run([tmux, "-L", run.name, "kill-server"], env=env, check=True)
        model.shutdown()
        model.server_close()


if __name__ == "__main__":
    main()
