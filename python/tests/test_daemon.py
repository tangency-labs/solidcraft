"""Publishing a Python session file must leave other files and sessions alone."""

from __future__ import annotations

import json
from unittest.mock import Mock

import pytest

from solidcraft import _daemon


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
    monkeypatch.setattr(__main__, "daemon_running", lambda: True)
    monkeypatch.setattr(__main__, "Remote", lambda: remote)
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
    with pytest.raises(OSError, match="no stream"):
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
