"""Publishing a Python session file must leave other files and sessions alone."""

from __future__ import annotations

import json
import threading
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from pathlib import Path
from unittest.mock import Mock

import pytest

from solidcraft import _daemon, _mcp


@pytest.fixture
def daemon(monkeypatch):
    client = Mock()
    server = Mock()

    class Server(_daemon.socketserver.ThreadingTCPServer):
        def __init__(self, address, handler):
            server.bind()
            self.server_address = ("127.0.0.1", 1234)

        server_close = server.close
        serve_forever = server.run

    monkeypatch.setattr(_daemon, "Client", Mock(return_value=client))
    monkeypatch.setattr(_daemon.socketserver, "ThreadingTCPServer", Server)
    return client, server


def test_publishing_a_session_preserves_a_neighbouring_tmp_file(tmp_path, daemon):
    client, server = daemon
    path = tmp_path / "session.json"
    neighbour = tmp_path / "session.tmp"
    neighbour.write_text("unrelated")

    def read_session():
        assert json.loads(path.read_text())["port"] == 1234

    server.run.side_effect = read_session
    _daemon.serve([], path)
    server.run.assert_called_once()
    assert neighbour.read_text() == "unrelated"
    assert not path.exists()
    client.close.assert_called_once()
    server.close.assert_called_once()


def test_a_failed_session_publish_removes_only_its_staging_file(tmp_path, daemon):
    client, server = daemon
    path = tmp_path / "session.json"
    path.mkdir()  # A file cannot replace a directory.
    with pytest.raises(OSError):
        _daemon.serve([], path)
    assert list(tmp_path.iterdir()) == [path]
    assert path.is_dir()
    client.close.assert_called_once()
    server.close.assert_called_once()
    server.run.assert_not_called()


def test_bind_failure_closes_the_client_before_publishing(tmp_path, daemon):
    client, server = daemon
    server.bind.side_effect = OSError("bind failed")
    with pytest.raises(OSError, match="bind failed"):
        _daemon.serve([], tmp_path / "session.json")
    client.close.assert_called_once()
    assert not list(tmp_path.iterdir())


@pytest.mark.parametrize("replacement", [json.dumps({"token": "another session"}), "[]"])
def test_shutdown_leaves_a_replacement_session_alone(tmp_path, daemon, replacement):
    _, server = daemon
    path = tmp_path / "session.json"
    server.run.side_effect = lambda: path.write_text(replacement)
    _daemon.serve([], path)
    assert path.read_text() == replacement


@pytest.mark.parametrize(
    "record",
    [
        None,
        [],
        {},
        {"port": 1234},
        *({"port": 1234, "token": bad} for bad in (None, [], 1, "", "é")),
        *({"port": bad, "token": "test"} for bad in (None, [], True, 1.5, 0, -1, 65536, 1 << 64)),
    ],
)
def test_invalid_session_files_do_not_open_a_connection(tmp_path, monkeypatch, record):
    path = tmp_path / "session.json"
    path.write_text(json.dumps(record))
    connect = Mock(side_effect=AssertionError("unexpected connection"))
    monkeypatch.setattr(_daemon.socket, "create_connection", connect)
    assert not _daemon.daemon_running(path)
    with pytest.raises(_daemon.SolidCraftError, match="session file"):
        _daemon.Remote(path)


@pytest.fixture
def endpoint(tmp_path, monkeypatch):
    path = tmp_path / "session.json"
    path.write_text(json.dumps({"port": 1234, "token": "test"}))
    sock = Mock()
    monkeypatch.setattr(_daemon.socket, "create_connection", Mock(return_value=sock))
    return path, sock


def test_stop_command_closes_the_connection(monkeypatch):
    from solidcraft import __main__

    remote = Mock()
    monkeypatch.setattr(__main__, "connect_daemon", lambda: remote)
    assert __main__.main(["stop"]) == 0
    remote.stop.assert_called_once()
    remote.close.assert_called_once()


def test_a_failed_daemon_handshake_closes_the_stream_and_socket(endpoint):
    path, sock = endpoint
    stream = sock.makefile.return_value
    stream.readline.return_value = b'{"error":"bad token"}\n'
    with pytest.raises(_daemon.SolidCraftError, match="bad token"):
        _daemon.Remote(path)
    stream.close.assert_called_once()
    sock.close.assert_called_once()


def test_a_failed_socket_wrap_closes_the_socket(endpoint):
    path, sock = endpoint
    sock.makefile.side_effect = OSError("no stream")
    with pytest.raises(_daemon.SolidCraftError, match="no stream"):
        _daemon.Remote(path)
    sock.close.assert_called_once()


def test_remote_accepts_a_decimal_port_string(endpoint):
    path, sock = endpoint
    path.write_text(json.dumps({"port": "1234", "token": "test"}))
    sock.makefile.return_value.readline.return_value = b'{"result":{}}\n'
    remote = _daemon.Remote(path)
    remote.close()
    _daemon.socket.create_connection.assert_called_once_with(("127.0.0.1", 1234), timeout=None)


def test_remote_closes_the_socket_even_if_the_stream_fails(endpoint):
    path, sock = endpoint
    stream = sock.makefile.return_value
    stream.readline.return_value = b'{"result":{"server_version":"1"}}\n'
    remote = _daemon.Remote(path)
    assert remote.server_version == "1"
    stream.close.side_effect = OSError("flush failed")
    remote.close()
    sock.close.assert_called_once()


@pytest.fixture
def running(tmp_path, monkeypatch):
    path = tmp_path / "session.json"
    monkeypatch.setenv("SOLIDCRAFT_SESSION", str(path))
    child = Mock()
    child.poll.return_value = None
    child.stdout.readline.return_value = '{"id":1,"result":{}}'
    monkeypatch.setattr(_mcp.subprocess, "Popen", Mock(return_value=child))
    ready = threading.Event()
    with ThreadPoolExecutor() as pool:
        task = pool.submit(_daemon.serve, [], path, cli="test-cli", ready=ready)
        try:
            assert ready.wait(5)
            yield child, path, task
        finally:
            if not task.done() and path.exists():
                with closing(_daemon.Remote()) as remote:
                    remote.stop()
            task.result(timeout=5)


def test_ended_child_reports_recovery_and_can_still_stop(running, capsys):
    import solidcraft
    from solidcraft import __main__

    child, _, task = running
    assert _daemon.daemon_running()
    assert __main__.main(["status"]) == 0
    with closing(_daemon.Remote()) as remote:
        child.poll.return_value = -9
        assert __main__.main(["status"]) == 1
        assert not _daemon.daemon_running()
        message = "SolidCraft has ended"
        out = capsys.readouterr().out
        assert message in out and "solidcraft-session stop" in out and "solidcraft-session serve" in out
        with pytest.raises(_daemon.SolidCraftError, match=message):
            solidcraft.session()
        with pytest.raises(_daemon.SolidCraftError, match=message):
            remote.call_tool("measure", {})
    assert __main__.main(["stop"]) == 0
    task.result(timeout=5)


@pytest.mark.parametrize("failure", ["broken pipe", "eof"])
def test_child_lost_during_a_call_marks_the_session_ended(running, failure):
    child, _, _ = running
    with closing(_daemon.Remote()) as remote:
        child.stdout.readline.return_value = '{"id":2,"error":"bad command"}'
        with pytest.raises(_daemon.SolidCraftError, match="bad command"):
            remote.call_tool("solid.box", {})
        assert _daemon.daemon_running()
        if failure == "broken pipe":
            child.stdin.write.side_effect = BrokenPipeError()
        else:
            child.stdout.readline.return_value = ""
        with pytest.raises(_daemon.SolidCraftError, match="SolidCraft has ended"):
            remote.call_tool("measure", {})
        assert not _daemon.daemon_running()


def test_second_serve_preserves_the_first_session(running, capsys):
    from solidcraft import __main__

    _, path, _ = running
    original = path.read_bytes()
    assert __main__.main(["serve"]) == 1
    assert "already running" in capsys.readouterr().err
    assert path.read_bytes() == original
    _mcp.subprocess.Popen.assert_called_once()
    assert _daemon.daemon_running()


def test_concurrent_serve_is_refused_before_publication(tmp_path, daemon):
    _, server = daemon
    path = tmp_path / "session.json"
    binding = threading.Event()
    release = threading.Event()

    def bind():
        binding.set()
        assert release.wait(5)

    server.bind.side_effect = bind
    with ThreadPoolExecutor() as pool:
        first = pool.submit(_daemon.serve, [], path)
        try:
            assert binding.wait(5)
            assert not path.exists()
            with pytest.raises(_daemon.SolidCraftError, match="already running"):
                _daemon.serve([], path)
            _daemon.Client.assert_called_once()
        finally:
            release.set()
            first.result()
    assert not list(tmp_path.iterdir())


@pytest.mark.parametrize("lock_error", [PermissionError, OSError])
def test_serve_reports_lock_open_error(tmp_path, daemon, monkeypatch, capsys, lock_error):
    from solidcraft import __main__

    path = tmp_path / "session.json"
    monkeypatch.setenv("SOLIDCRAFT_SESSION", str(path))
    with monkeypatch.context() as patch:
        patch.setattr(_daemon.os, "open", Mock(side_effect=lock_error("access denied")))
        assert __main__.main(["serve"]) == 1
    error = capsys.readouterr().err
    assert "could not claim SolidCraft session lock" in error
    assert "access denied" in error
    assert not path.exists()
    _daemon.Client.assert_not_called()


@pytest.mark.skipif(_daemon.os.name == "nt", reason="flock is used on POSIX")
def test_serve_reports_flock_error(tmp_path, daemon, monkeypatch, capsys):
    import fcntl
    from solidcraft import __main__

    path = tmp_path / "session.json"
    monkeypatch.setenv("SOLIDCRAFT_SESSION", str(path))
    monkeypatch.setattr(fcntl, "flock", Mock(side_effect=OSError("lock unavailable")))
    assert __main__.main(["serve"]) == 1
    assert "lock unavailable" in capsys.readouterr().err
    _daemon.Client.assert_not_called()


@pytest.mark.parametrize("connect_error", [ConnectionRefusedError, TimeoutError, OSError])
def test_serve_checks_existing_daemon_and_can_replace_a_stale_endpoint(endpoint, daemon, connect_error):
    path, sock = endpoint
    original = path.read_bytes()
    stream = sock.makefile.return_value
    stream.readline.return_value = b'{"result":{"server_version":"1"}}\n'
    with pytest.raises(_daemon.SolidCraftError, match="already running"):
        _daemon.serve([], path)
    assert path.read_bytes() == original
    _daemon.Client.assert_not_called()
    _daemon.socket.create_connection.side_effect = connect_error()
    _daemon.serve([], path)
    _daemon.Client.assert_called_once()
    assert not path.exists()


@pytest.mark.parametrize("connect_error", [ConnectionRefusedError, TimeoutError, OSError])
def test_failed_connect_falls_back_to_headless(endpoint, monkeypatch, connect_error):
    import solidcraft
    from solidcraft import _session

    path, _ = endpoint
    monkeypatch.setenv("SOLIDCRAFT_SESSION", str(path))
    _daemon.socket.create_connection.side_effect = connect_error()
    headless = Mock()
    monkeypatch.setattr(_session, "headless", headless)
    assert solidcraft.session() is headless.return_value
    headless.assert_called_once()


@pytest.mark.parametrize("reply", [TimeoutError(), b"", b"not JSON\n", b'{"error":"bad token"}\n', b'{"result":"wrong"}\n'])
def test_unresponsive_daemon_is_not_replaced_or_mistaken_for_no_session(endpoint, daemon, monkeypatch, capsys, reply):
    import solidcraft
    from solidcraft import __main__

    path, sock = endpoint
    monkeypatch.setenv("SOLIDCRAFT_SESSION", str(path))
    original = path.read_bytes()
    if isinstance(reply, BaseException):
        sock.makefile.return_value.readline.side_effect = reply
    else:
        sock.makefile.return_value.readline.return_value = reply
    with pytest.raises(_daemon.SolidCraftError, match="could not get information"):
        _daemon.serve([], path)
    with pytest.raises(_daemon.SolidCraftError, match="could not get information"):
        solidcraft.session()
    assert __main__.main(["status"]) == 1
    assert __main__.main(["stop"]) == 1
    error = capsys.readouterr().err
    assert "could not get information" in error
    assert str(path) in error
    assert "delete the session file if no SolidCraft session is running" in error
    assert path.read_bytes() == original
    _daemon.Client.assert_not_called()


def test_endpoint_permission_error_is_not_mistaken_for_no_session(endpoint, monkeypatch):
    import solidcraft

    path, sock = endpoint
    monkeypatch.setenv("SOLIDCRAFT_SESSION", str(path))
    original = path.read_bytes()
    read_text = Path.read_text

    def read(p, *args, **kwargs):
        if p == path:
            raise PermissionError("permission denied")
        return read_text(p, *args, **kwargs)

    monkeypatch.setattr(Path, "read_text", read)
    with pytest.raises(_daemon.SolidCraftError, match="permission denied"):
        solidcraft.session()
    with pytest.raises(_daemon.SolidCraftError, match="permission denied"):
        _daemon.serve([], path)
    sock.makefile.assert_not_called()
    assert path.read_bytes() == original


def test_stop_waits_for_child_and_releases_claim(running):
    from solidcraft import __main__

    child, path, task = running
    closing_child = threading.Event()
    release = threading.Event()

    def wait(timeout):
        closing_child.set()
        assert release.wait(5)
        return 0

    child.wait.side_effect = wait
    with ThreadPoolExecutor() as pool:
        stop = pool.submit(__main__.main, ["stop"])
        try:
            assert closing_child.wait(5)
            assert not stop.done()
        finally:
            release.set()
        assert stop.result(timeout=5) == 0
    assert not path.exists()
    assert not path.with_name(path.name + ".lock").exists()
    task.result(timeout=5)


def test_stop_reports_a_missing_confirmation(endpoint):
    path, sock = endpoint
    stream = sock.makefile.return_value
    stream.readline.side_effect = [b'{"result":{}}\n', TimeoutError()]
    with closing(_daemon.Remote(path)) as remote:
        with pytest.raises(_daemon.SolidCraftError, match="could not stop"):
            remote.stop()
    sock.settimeout.assert_called_with(_daemon._STOP_TIMEOUT)
