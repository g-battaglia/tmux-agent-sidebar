#!/usr/bin/env python3
"""Click agents through a real tmux client on a private socket (after cargo build --release)."""

import os
from pathlib import Path
import pty
import select
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
BINARY = (
    Path(sys.argv[1]).resolve()
    if len(sys.argv) > 1
    else ROOT / "target/release/tmux-agent-sidebar"
)


def wait_for(check):
    """Wait for a hook or render to finish, without assuming a fixed startup time."""
    for _ in range(100):
        if check():
            return
        time.sleep(0.04)
    raise AssertionError(f"Timed out: {check}")


def exercise(home):
    """Leave the keyboard cursor in background sidebars, then jump over a decoy window."""
    (home / "claude").symlink_to("/bin/sleep")
    (home / "curl").symlink_to("/usr/bin/false")
    env = dict(
        HOME=str(home),
        SHELL="/bin/sh",
        LANG="en_US.UTF-8",
        TERM="xterm-256color",
        PATH=f"{home}:{os.environ['PATH']}",
    )
    cmd = ["tmux", "-S", str(home / "test.sock"), "-f", "/dev/null"]

    def tm(*args):
        return subprocess.check_output(
            cmd + list(args), cwd=home, env=env, text=True
        ).strip()

    def sidebar(work):
        return tm(
            "list-panes",
            "-t",
            work,
            "-F",
            "#{pane_id}",
            "-f",
            "#{==:#{@pane_role},sidebar}",
        )

    def cursor(work):
        # Only inspect the selection attribute, not text or a theme-dependent screenshot.
        return "48;5;239" in tm("capture-pane", "-ep", "-t", sidebar(work))

    def current():
        return tm("list-clients", "-F", "#{pane_id}")

    def drain_client():
        """Read all terminal updates, including frames overwritten before capture-pane."""
        chunks = []
        while select.select([master], [], [], 0.02)[0]:
            chunk = os.read(master, 65536)
            if not chunk:
                break
            chunks.append(chunk)
        return b"".join(chunks)

    def click(destination):
        # Obtain the actual row after layout, including group headers and spacer lines.
        pane = sidebar(current())
        lines = tm("capture-pane", "-pt", pane).splitlines()
        y = (
            next(i for i, line in enumerate(lines) if line.strip(" │") == destination)
            + 2
        )
        os.write(master, f"\033[<0;5;{y}M\033[<0;5;{y}m".encode())

    master, slave = pty.openpty()
    client = None
    try:
        for name, create in [
            ("alpha", ["new-session", "-ds", "one"]),
            ("beta", ["new-session", "-ds", "two"]),
            ("gamma", ["new-window", "-dt", "two"]),
        ]:
            (home / name).mkdir()
            work = tm(
                *create,
                "-P",
                "-F",
                "#{pane_id}",
                "-c",
                str(home / name),
                f"exec {home}/claude 60",
            )
            tm(
                "set",
                "-pt",
                work,
                "@pane_agent",
                "claude",
                ";",
                "set",
                "-pt",
                work,
                "@pane_status",
                "running",
            )
        for key, value in [
            ("mouse", "on"),
            ("status", "off"),
            ("@agent_sidebar_bin", str(BINARY)),
            ("@sidebar_width", "36"),
            ("@sidebar_bottom_height", "0"),
            ("@sidebar_sync", "on"),
            ("@sidebar_agents_frame", "on"),
            ("@sidebar_visible", "on"),
            ("@sidebar_pulse", "off"),
        ]:
            tm("set", "-g", key, value)
        client = subprocess.Popen(
            cmd + ["attach", "-t", "one"],
            cwd=home,
            env=env,
            stdin=slave,
            stdout=slave,
            stderr=slave,
        )
        assert select.select([master], [], [], 2)[0]
        tm("source-file", str(ROOT / "agent-sidebar.conf"))
        for work in ("%0", "%1", "%2"):
            wait_for(
                lambda: (
                    sidebar(work)
                    and "gamma" in tm("capture-pane", "-pt", sidebar(work))
                )
            )
        # Simulate a sidebar left focused in both a detached session and its inactive window.
        for work in ("%1", "%2"):
            tm("select-pane", "-t", sidebar(work))
        tm("select-pane", "-t", sidebar("%0"))
        wait_for(lambda: cursor("%0"))
        assert b"48;5;239" in drain_client(), (
            "Expected the keyboard cursor on the attached terminal"
        )
        tm("select-pane", "-t", "%0")
        wait_for(lambda: not cursor("%0"))
        time.sleep(1.2)  # Allow a complete periodic refresh in every hidden window.
        stale = [work for work in ("%1", "%2") if cursor(work)]
        tm(
            "set-hook",
            "-g",
            "client-session-changed",
            'set -agF @visited "#{window_id},"',
        )
        drain_client()
        route = [("gamma", "%2"), ("beta", "%1"), ("alpha", "%0")]
        flashes = []
        for target, work in route * 4:
            click(target)
            wait_for(lambda: current() == work)
            if b"48;5;239" in drain_client() or cursor(work):
                flashes.append(target)
        visited = tm("show", "-gqv", "@visited")
        print(
            f"Hidden cursors: {stale}; session switches: {visited}; flashes: {flashes}"
        )
        assert not stale and not flashes, (
            "Unexpected keyboard selection during mouse navigation"
        )
        # tmux fires client-session-changed even for a switch-client within session two.
        assert visited == "@2,@1,@0," * 4, (
            "Expected direct jumps without an intermediate window"
        )
        print("OK: keyboard focus and 12 same-session / cross-session clicks")

        # Force a four-line viewport over an eight-line list. Active panes differ,
        # but neither a resize nor a focus change may scroll a synced window.
        panes = [sidebar(work) for work in ("%0", "%1", "%2")]
        for pane in panes:
            tm("resize-window", "-t", pane, "-y", "8")

        def all_at(name):
            return all(
                tm("capture-pane", "-pt", pane).splitlines()[3].strip(" │") == name
                for pane in panes
            )

        wait_for(lambda: all_at("alpha"))
        drain_client()
        os.write(master, b"\033[<65;5;4M")  # Wheel down three lines.
        wait_for(lambda: all_at("beta"))
        assert tm("show", "-gv", "@sidebar_scroll") == "3"
        click("beta")
        wait_for(lambda: current() == "%1")
        # The destination can have a keyboard cursor outside the viewport.
        # Merely focusing its sidebar must not bring that cursor back into view.
        tm("select-pane", "-t", panes[1])
        wait_for(lambda: current() == panes[1])
        time.sleep(1.2)
        assert all_at("beta"), "Focusing the sidebar scrolled to a stale cursor"
        tm("select-pane", "-t", "%1")
        wait_for(lambda: current() == "%1")
        time.sleep(1.2)
        assert all_at("beta"), "Focus or refresh moved the shared viewport"
        os.write(master, b"\033[<64;5;4M")
        wait_for(lambda: all_at("alpha"))
        print("OK: shared wheel offset survives clicks, focus changes and refreshes")

        # Exercise both rows, including empty states and right-aligned digits.
        header, top, bottom = tm("capture-pane", "-pt", panes[1]).splitlines()[:3]
        assert header.startswith("╭ Agents ") and header.endswith(" All repos ▾ ╮")
        for x, y, value in [
            (top.index("Run"), 2, "running"),
            (top.index("BG"), 2, "background"),
            (bottom.index("◐"), 3, "waiting"),
            (bottom.index("Idle"), 3, "idle"),
            (bottom.rindex("0"), 3, "error"),
            (top.index("All"), 2, "all"),
        ]:
            os.write(master, f"\033[<0;{x + 1};{y}M\033[<0;{x + 1};{y}m".encode())
            wait_for(lambda: tm("show", "-gqv", "@sidebar_filter") == value)
            time.sleep(0.18)  # Beyond the built-in filter click debounce.
            if value == "running":
                # A gutter click should neither select a neighbor nor move the list.
                gutter = bottom.index("○") - 1  # 1-based, two cells before the icon
                os.write(master, f"\033[<0;{gutter};3M\033[<0;{gutter};3m".encode())
                time.sleep(0.18)
                assert tm("show", "-gv", "@sidebar_filter") == value
        wait_for(lambda: all_at("alpha"))
        print("OK: framed status counters receive clicks at their rendered positions")
    finally:
        subprocess.run(
            cmd + ["kill-server"], cwd=home, env=env, stderr=subprocess.DEVNULL
        )
        os.close(slave)
        os.close(master)
        if client:
            client.wait(timeout=3)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir="/tmp") as directory:
        exercise(Path(directory))
