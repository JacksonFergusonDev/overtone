"""Tests for clear_conflicts.py.

The only processes stopped here are ones a test started itself.
"""

from __future__ import annotations

import json
import os
import shutil
import socket
import subprocess
import sys
import threading
from collections.abc import Iterator
from pathlib import Path

import pytest

import clear_conflicts as cc

SCRIPT = Path(cc.__file__)


class World:
    """Stands in for the processes on the machine and the person at the terminal."""

    def __init__(self) -> None:
        self.ports: dict[int, list[int]] = {}
        self.stopped: list[int] = []
        self.answers: list[str] = []
        self.tty = True


@pytest.fixture
def world(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> World:
    world = World()
    monkeypatch.setattr(cc, "REPO", tmp_path)
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(shutil, "which", lambda name: f"/usr/bin/{name}")
    monkeypatch.setattr(cc, "listening", lambda port: world.ports.get(port, []))
    monkeypatch.setattr(cc, "alive", lambda pid: pid not in world.stopped)
    monkeypatch.setattr(cc, "describe", lambda pid: None)
    monkeypatch.setattr(cc, "stop", world.stopped.append)
    monkeypatch.setattr(cc, "interactive", lambda: world.tty)
    monkeypatch.setattr(cc, "ask", lambda question: world.answers.pop(0))
    return world


def test_prints_the_port_when_nothing_is_in_the_way(
    world: World, capsys: pytest.CaptureFixture[str]
) -> None:
    assert cc.main(["--port", "1420", "--offer-port"]) == 0
    assert capsys.readouterr().out == "1420\n"


@pytest.mark.parametrize(
    ("tty", "answers"),
    [(False, []), (True, [""]), (True, ["u"])],
    ids=["no terminal", "default", "use"],
)
def test_moves_to_the_next_free_pair_of_ports(
    world: World, capsys: pytest.CaptureFixture[str], tty: bool, answers: list[str]
) -> None:
    # 1422 is free but 1423, its hot reload port, is not.
    world.ports = {1420: [10], 1423: [11]}
    world.tty, world.answers = tty, answers
    assert cc.main(["--port", "1420", "--offer-port"]) == 0
    assert capsys.readouterr().out == "1424\n"
    assert world.stopped == []


def test_stops_the_dev_server_and_keeps_the_port(
    world: World, capsys: pytest.CaptureFixture[str]
) -> None:
    world.ports, world.answers = {1420: [10]}, ["s"]
    assert cc.main(["--port", "1420", "--offer-port"]) == 0
    assert capsys.readouterr().out == "1420\n"
    assert world.stopped == [10]


def test_keeps_the_port_after_stopping_when_every_fallback_is_taken(
    world: World, capsys: pytest.CaptureFixture[str]
) -> None:
    world.ports = {port: [port] for port in (1420, 1422, 1424, 1426, 1428)}
    world.answers = ["y"]
    assert cc.main(["--port", "1420", "--offer-port"]) == 0
    assert capsys.readouterr().out == "1420\n"
    assert world.stopped == [1420]


@pytest.mark.parametrize(
    ("tty", "answers", "offer"),
    [(False, [], []), (True, [""], []), (True, ["q"], ["--offer-port"])],
    ids=["no terminal", "default no", "quit"],
)
def test_stops_nothing_without_a_yes(
    world: World, tty: bool, answers: list[str], offer: list[str]
) -> None:
    world.ports = {1420: [10]}
    world.tty, world.answers = tty, answers
    assert cc.main(["--port", "1420", *offer]) == 1
    assert world.stopped == []


def test_shows_a_process_on_two_ports_once(world: World) -> None:
    world.ports, world.answers = {1420: [10], 1421: [10]}, ["yes"]
    assert cc.main(["--port", "1420", "--port", "1421"]) == 0
    assert world.stopped == [10]


@pytest.mark.parametrize(
    ("answer", "status", "stopped"), [("y", 0, [20]), ("n", 1, [])]
)
def test_asks_before_stopping_a_running_app(
    world: World,
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
    answer: str,
    status: int,
    stopped: list[int],
) -> None:
    app = f"{tmp_path.resolve()}/target/debug/Overtone"
    processes = f"   20 {app} --flag\n   21 vim {app}\n   22 {app}-helper\n"
    monkeypatch.setattr(cc, "REPO", tmp_path.resolve())
    monkeypatch.setattr(cc, "output", lambda *command: processes)
    world.answers = [answer]
    assert cc.main(["--binary", "target/debug/Overtone"]) == status
    assert world.stopped == stopped


def lock(cache: Path, **entry: object) -> None:
    (cache / "lock").mkdir(parents=True)
    (cache / "lock" / "server.json").write_text(json.dumps(entry, indent=2))


@pytest.mark.parametrize(
    ("entry", "command", "found"),
    [
        ({"command": "dev", "pid": 30}, "node vite.js", [30]),
        # The PID was reused by something else.
        ({"command": "dev", "pid": 30}, "vim notes.txt", []),
        ({"command": "build", "pid": 30}, "node vite.js", []),
        ({"command": "dev"}, "node vite.js", []),
    ],
)
def test_reads_vite_locks(
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
    entry: dict[str, object],
    command: str,
    found: list[int],
) -> None:
    lock(tmp_path / "node_modules" / ".vite", **entry)
    monkeypatch.setattr(cc, "output", lambda *args: command)
    assert [pid for pid, _ in cc.vite_servers(str(tmp_path))] == found


def test_prunes_only_idle_caches_outside_the_sequence(tmp_path: Path) -> None:
    modules = tmp_path / "node_modules"
    for name in (".vite", ".vite-port-1422", ".vite-port-3000"):
        (modules / name).mkdir(parents=True)
    lock(modules / ".vite-port-4000", command="dev", pid=os.getpid())
    cc.prune_caches(str(tmp_path), 1420)
    assert sorted(path.name for path in modules.iterdir()) == [
        ".vite",
        ".vite-port-1422",
        ".vite-port-4000",
    ]


@pytest.mark.parametrize(
    "arguments", [["--offer-port"], ["--prot", "1420"], ["--port", "vite"]]
)
def test_rejects_bad_arguments(arguments: list[str]) -> None:
    with pytest.raises(SystemExit) as error:
        cc.parse(arguments)
    assert error.value.code == 2


@pytest.fixture
def sleeper(request: pytest.FixtureRequest) -> Iterator[subprocess.Popen[str]]:
    """A child that sleeps, reaped as soon as it exits so its PID goes away."""
    ignore = (
        "signal.signal(signal.SIGTERM, signal.SIG_IGN); "
        if getattr(request, "param", False)
        else ""
    )
    code = f"import signal, time; {ignore}print('ready', flush=True); time.sleep(600)"
    child = subprocess.Popen(
        [sys.executable, "-c", code], stdout=subprocess.PIPE, text=True
    )
    assert child.stdout is not None
    assert child.stdout.readline() == "ready\n"
    reaper = threading.Thread(target=child.wait)
    reaper.start()
    yield child
    child.kill()
    reaper.join()


def test_stops_a_process(sleeper: subprocess.Popen[str]) -> None:
    cc.stop(sleeper.pid, grace=30)
    assert sleeper.wait(timeout=30) == -15


@pytest.mark.parametrize("sleeper", [True], indirect=True)
def test_forces_a_process_that_ignores_the_request(
    sleeper: subprocess.Popen[str],
) -> None:
    cc.stop(sleeper.pid, grace=0.2)
    assert sleeper.wait(timeout=30) == -9


@pytest.mark.skipif(shutil.which("lsof") is None, reason="needs lsof")
def test_leaves_a_real_server_running_when_there_is_no_terminal() -> None:
    with socket.socket() as server:
        server.bind(("127.0.0.1", 0))
        server.listen()
        port = server.getsockname()[1]
        result = subprocess.run(
            [sys.executable, str(SCRIPT), "--port", str(port), "--offer-port"],
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=120,
            check=False,
        )
    output = f"stdout: {result.stdout}\nstderr: {result.stderr}"
    assert result.returncode == 0, output
    assert int(result.stdout) in cc.fallback_ports(port), output
    assert f"is listening on port {port}" in result.stderr, output
