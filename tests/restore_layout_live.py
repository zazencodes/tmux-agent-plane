#!/usr/bin/env python3
# /// script
# requires-python = ">=3.11"
# dependencies = ["pyte==0.8.2"]
# ///
"""Layout recovery on tmux 3.8 with private HOME/XDG roots and isolated servers.

Usage: uv run tests/restore_layout_live.py target/debug/tmux-agent-plane

Fixture Pi processes use no model or real agent CLI. Agent operations use the plane CLI;
raw tmux only builds plain-shell scaffolding, reads metadata and ends isolated servers.
"""

import json
import shutil
import subprocess

from restore_live import Harness, RESULTS, SOURCE, check


def json_panes(node):
    if node["t"] == "p":
        return [node]
    return [pane for child in node["c"] for pane in json_panes(child)]


def shape(node):
    geometry = (node["t"], node["w"], node["h"], node["x"], node["y"])
    return geometry + (tuple(shape(c) for c in node.get("c", [])),)


def legacy_layout(root):
    """Encode the same saved geometry as a pre-3.8 roster would hold it."""

    def cell(node):
        geometry = f"{node['w']}x{node['h']},{node['x']},{node['y']}"
        if node["t"] == "p":
            return geometry + "," + node["I"].lstrip("%")
        opening, closing = ("{", "}") if node["t"] == "h" else ("[", "]")
        return geometry + opening + ",".join(cell(c) for c in node["c"]) + closing

    body = cell(root)
    checksum = 0
    for byte in body.encode():
        checksum = (((checksum >> 1) | ((checksum & 1) << 15)) + byte) & 0xFFFF
    return f"{checksum:04x},{body}"


def layouts(legacy=False, permuted=False):
    label = "legacy" if legacy else "JSON permuted indexes" if permuted else "JSON"
    h = Harness("tap-lyt-")
    try:
        subprocess.run(
            [
                "cc",
                "-Wall",
                "-Wextra",
                "-Werror",
                str(SOURCE / "fixtures/restore/pi.c"),
                "-o",
                str(h.bin / "pi"),
            ],
            check=True,
        )
        work = h.root / "work"
        folders = [work / name for name in ("one", "two", "three")]
        for folder in folders:
            folder.mkdir(parents=True)
        h.server("layouts", work)
        h.tmux("set-option", "-g", "pane-base-index", "1")
        # Both panes are plain shells before the CLI starts any agents.
        top = h.tmux("display-message", "-p", "-t", "layouts:0", "#{pane_id}")
        bottom = h.tmux(
            "split-window",
            "-v",
            "-d",
            "-t",
            top,
            "-P",
            "-F",
            "#{pane_id}",
            "-c",
            str(work),
            "/bin/sh",
        )
        names = ["layout-one", "layout-two", "layout-three"]
        for name, folder, parent in zip(names[:2], folders[:2], (top, bottom)):
            h.plane(
                "spawn",
                "pi",
                "--in",
                "pane",
                "--cwd",
                str(folder),
                "--name",
                name,
                env=dict(h.env, TMUX_PANE=parent),
            )
            h.eventually(name, lambda n=name: h.agent(n))
        second = h.agent(names[1])
        h.plane(
            "spawn",
            "pi",
            "--in",
            "pane",
            "--cwd",
            str(folders[2]),
            "--name",
            names[2],
            env=dict(h.env, TMUX_PANE=second["pane"]),
        )
        h.eventually(names[2], lambda: h.agent(names[2]))
        h.plane("toggle-sidebar", second["window"])
        before = next(w for w in h.windows().values() if len(w["panes"]) == 5)
        native = json.loads(before["layout"])
        check(
            f"{label}: tmux emits native V2 with a sidebar",
            native["V"] == 2 and len(before["sidebars"]) == 1,
        )

        def recorded():
            roster = h.json("roster.json")
            if not roster or len(roster["windows"]) != 1:
                return None
            window = roster["windows"][0]
            panes = json_panes(json.loads(window["layout"])["L"])
            return roster if len(window["panes"]) == 5 and len(panes) == 5 else None

        roster = h.eventually("sidebar-free roster", recorded)
        window = roster["windows"][0]
        saved = json.loads(window["layout"])
        panes = json_panes(saved["L"])
        check(
            f"{label}: sidebar stripped without losing nested rows and columns",
            saved["L"]["t"] == "v"
            and saved["L"]["w"] == native["L"]["w"]
            and all(c["t"] == "h" for c in saved["L"]["c"])
            and before["sidebars"][0] not in [p["I"] for p in panes],
        )
        expected_shape = shape(saved["L"])
        if permuted:
            # JSON restore assigns by i, not the old I or tree traversal order.
            panes[0]["i"], panes[-1]["i"] = panes[-1]["i"], panes[0]["i"]
            for pane in panes:
                pane.pop("a", None)
            panes[0].pop("l", None)
            panes[0]["a"] = True
            window["layout"] = json.dumps(saved)
        if legacy:
            window["layout"] = legacy_layout(saved["L"])
        expected_positions = [
            (p["x"], p["y"], p["w"], p["h"])
            for p in sorted(panes, key=lambda p: p["i"])
        ]
        h.kill_server()
        h.server("anchor", work)
        h.eventually("pending fixture restore", lambda: h.json("restore.json"))
        # Plain JSON uses the actual recorder output unchanged; other cases exercise old
        # saved layouts and valid pane-index ordering that differs from spatial ordering.
        if legacy or permuted:
            (h.state / "restore.json").write_text(json.dumps(roster))
        restored = h.plane("restore", "--no-tasks")
        check(
            f"{label}: restore applies the saved layout without errors",
            "not restored" not in restored.stderr
            and all(name in restored.stdout for name in names),
        )
        h.eventually(
            "fixture agents restored",
            lambda: len((h.index() or {}).get("agents", [])) == 3,
        )
        rebuilt = h.windows()[("layouts", window["index"])]
        actual_root = json.loads(rebuilt["layout"])["L"]
        actual = sorted(json_panes(actual_root), key=lambda p: p["i"])
        if (
            shape(actual_root) != expected_shape
            or [p["cwd"] for p in rebuilt["panes"]]
            != [p["cwd"] for p in window["panes"]]
            or [(p["x"], p["y"], p["w"], p["h"]) for p in actual] != expected_positions
        ):
            print(
                json.dumps(
                    {
                        "saved": saved,
                        "rebuilt": rebuilt,
                        "expected_panes": window["panes"],
                    },
                    indent=2,
                )
            )
        check(
            f"{label}: pane order, geometry and cwd survive restore",
            shape(actual_root) == expected_shape
            and [p["cwd"] for p in rebuilt["panes"]]
            == [p["cwd"] for p in window["panes"]]
            and [(p["x"], p["y"], p["w"], p["h"]) for p in actual]
            == expected_positions,
        )
        if permuted:
            check(
                f"{label}: active pane metadata survives application",
                [i for i, p in enumerate(actual) if p.get("a")]
                == [
                    i
                    for i, p in enumerate(sorted(panes, key=lambda p: p["i"]))
                    if p.get("a")
                ],
            )
        check(
            f"{label}: no restore or tracking faults",
            "⚠" not in h.status()
            and "[restore:roster] ERROR" not in (h.state / "daemon.log").read_text(),
        )
    finally:
        for name in ("layout-one", "layout-two", "layout-three"):
            h.plane("kill", name, check=False)
        h.stop()
    shutil.rmtree(h.root)


if __name__ == "__main__":
    layouts()
    layouts(legacy=True)
    layouts(permuted=True)
    print(json.dumps({"passed": True, "checks": len(RESULTS)}))
