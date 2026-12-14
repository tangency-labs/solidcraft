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
