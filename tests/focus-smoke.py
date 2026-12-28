#!/usr/bin/env python3
"""Click agents through a real tmux client on a private socket (after cargo build --release)."""

import os
from pathlib import Path
import pty
import re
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


def exercise(home, bottom_height):
    """Exercise both panel focus and navigation without a bottom panel."""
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

    def selected(work, name):
        """Inspect one frame: only the preview is shaded, only the local agent has ▸."""
        colored = tm("capture-pane", "-ept", sidebar(work)).splitlines()
        lines = [re.sub(r"\033\[[0-9;]*m", "", line) for line in colored]
        active = {"%0": "alpha", "%1": "beta", "%2": "gamma"}[work]
        titles = {line.strip(" │"): i + 1 for i, line in enumerate(lines[:-1])}
        shaded = [i for i, line in enumerate(colored) if "48;5;239" in line]
        pointers = [i for i, line in enumerate(lines) if "▸" in line]
        expected = [titles[active]] if active in titles else []
        return name in titles and shaded == [titles[name]] and pointers == expected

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
        tm("set", "-s", "focus-events", "on")
        tm("set", "-s", "escape-time", "0")
        tm("set", "-s", "extended-keys", "on")
        tm("bind", "-n", "M-h", "select-pane", "-L")
        for key, value in [
            ("mouse", "on"),
            ("status", "off"),
            ("@agent_sidebar_bin", str(BINARY)),
            ("@sidebar_width", "36"),
            ("@sidebar_bottom_height", str(bottom_height)),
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
        # A slow click must leave the highlight on the active title even if a
        # different global cursor was saved. Focus only changes the border.
        wait_for(lambda: selected("%0", "alpha"))
        tm("set", "-g", "@sidebar_cursor", "2")
        drain_client()
        tm("select-pane", "-t", sidebar("%0"))
        wait_for(lambda: current() == sidebar("%0"))
        time.sleep(1.15)
        assert selected("%0", "alpha"), "Passive focus moved the active highlight"
        drain_client()
        if bottom_height:
            pane = sidebar("%0")

            def borders(agents, bottom):
                # tmux omits redundant color escapes on the left when the two
                # borders match. The right corners follow colored title text.
                rows = tm("capture-pane", "-ept", pane).splitlines()
                return all(
                    rows[index].rsplit("38;5;", 1)[-1].startswith(f"{color}m")
                    for index, color in [(0, agents), (-bottom_height, bottom)]
                )

            wait_for(lambda: borders(153, 240))
            os.write(master, b"\033[B\033[B")
            wait_for(lambda: selected("%0", "gamma"))
            # Neither boundary should send the next arrow or Enter to Git.
            os.write(master, b"\033[B")
            wait_for(lambda: borders(153, 240) and selected("%0", "alpha"))
            os.write(master, b"\033[A")
            wait_for(lambda: borders(153, 240) and selected("%0", "gamma"))
            os.write(master, b"\r")
            wait_for(lambda: current() == "%2")
            os.write(master, b"\033h")
            wait_for(lambda: current() == sidebar("%2"))
            os.write(master, b"\033[B")
            wait_for(lambda: selected("%2", "alpha"))
            os.write(master, b"\r")
            wait_for(lambda: current() == "%0")
            os.write(master, b"\033h")
            wait_for(lambda: current() == pane)
            os.write(master, b"\033[A ")
            wait_for(lambda: borders(240, 153) and selected("%0", "alpha"))
            initial_filter = tm("show", "-gqv", "@sidebar_filter")
            for shortcut, expected in [(b"\t", "git"), (b"\033[Z", "activity")]:
                os.write(master, shortcut)
                wait_for(lambda: tm("show", "-gqv", "@sidebar_bottom_tab") == expected)
                assert tm("show", "-gqv", "@sidebar_filter") == initial_filter
                assert borders(240, 153)
            os.write(master, b"\033[A")
            wait_for(lambda: borders(153, 240) and selected("%0", "gamma"))
            # Send the terminal's actual Shift+Tab sequence. Exercise wraparound
            # at both ends and verify neither shortcut leaks to Activity/Git.
            for shortcut, expected in [
                (b"\033[Z", "error"),
                (b"\t", "all"),
                (b"\t", "running"),
                (b"\033[Z", "all"),
                (b"\t", "running"),
            ]:
                os.write(master, shortcut)
                wait_for(lambda: tm("show", "-gqv", "@sidebar_filter") == expected)
                assert tm("show", "-gqv", "@sidebar_bottom_tab") == "activity"
            # A click in the bottom panel's content, not just the tab title,
            # must also route the very next Tab to the tab switcher.
            y = int(tm("display", "-pt", pane, "#{pane_height}")) - bottom_height + 2
            os.write(master, f"\033[<0;5;{y}M\033[<0;5;{y}m\t".encode())
            wait_for(
                lambda: (
                    borders(240, 153)
                    and tm("show", "-gqv", "@sidebar_bottom_tab") == "git"
                )
            )
            assert tm("show", "-gqv", "@sidebar_filter") == "running"
            tm("select-pane", "-t", "%0")
            wait_for(lambda: borders(240, 240))
            print(
                "OK: panel borders, arrows, contextual Tab/Shift+Tab and filter wraparound"
            )
            return

        for key, expected in [
            ("B", "beta"),
            ("B", "gamma"),
            ("B", "alpha"),
            ("A", "gamma"),
        ]:
            os.write(master, f"\033[{key}".encode())
            wait_for(lambda: selected("%0", expected))
        assert b"48;5;239" in drain_client(), "Keyboard cursor was never painted"
        tm("send-keys", "-t", sidebar("%0"), "Escape")
        wait_for(lambda: selected("%0", "alpha"))
        os.write(master, b"\033[B")
        wait_for(lambda: selected("%0", "beta"))
        time.sleep(1.2)  # An ordinary refresh cannot move the keyboard preview.
        assert selected("%0", "beta")
        os.write(master, b"\r")
        wait_for(lambda: current() == "%1" and selected("%1", "beta"))
        wait_for(lambda: selected("%0", "alpha"))
        tm("select-pane", "-t", sidebar("%1"))
        os.write(master, b"\033[A")
        wait_for(lambda: selected("%1", "alpha"))
        os.write(master, b"\r")
        wait_for(lambda: current() == "%0" and selected("%0", "alpha"))
        wait_for(lambda: selected("%1", "beta") and selected("%2", "gamma"))
        print(
            "OK: arrows move only the background; Enter joins it with ▸ and Esc cancels"
        )
        tm(
            "set-hook",
            "-g",
            "client-session-changed",
            'set -agF @visited "#{window_id},"',
        )
        drain_client()
        route = [("gamma", "%2"), ("beta", "%1"), ("alpha", "%0")]
        for target, work in route * 4:
            # tmux can display the destination's cached frame before a refresh.
            # Check both sides of each switch, not only the eventual repaint.
            assert selected(work, target), "Stale highlight in hidden window"
            click(target)
            wait_for(lambda: current() == work)
            assert selected(work, target), "Wrong highlight on arrival"
            drain_client()
        visited = tm("show", "-gqv", "@visited")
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
        tm("select-pane", "-t", panes[0])
        os.write(master, b"\033[A")  # Wrap to the last agent, revealing only its title.
        wait_for(lambda: selected("%0", "gamma"))
        wait_for(lambda: tm("show", "-gqv", "@sidebar_scroll") == "4")
        os.write(master, b"\033[<64;5;4M")
        wait_for(lambda: tm("show", "-gqv", "@sidebar_scroll") == "1" and cursor("%0"))
        os.write(master, b"\033[<64;5;4M")
        wait_for(lambda: all_at("alpha"))
        drain_client()
        os.write(master, b"\033[<65;5;4M")  # Wheel down three lines.
        wait_for(lambda: all_at("beta"))
        assert tm("show", "-gv", "@sidebar_scroll") == "3"
        # The work pane (alpha) is now offscreen. Start at the visible beta
        # rather than moving the viewport back to alpha or a cached index.
        os.write(master, b"\033[B")
        wait_for(lambda: selected("%0", "beta"))
        assert all_at("beta")
        click("beta")
        wait_for(lambda: current() == "%1")
        wait_for(lambda: not cursor("%0"))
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
    for height in (8, 0):
        with tempfile.TemporaryDirectory(dir="/tmp") as directory:
            exercise(Path(directory), height)
