import io
import json

import pytest
from verifier_guard import cli


def payload(command: str) -> str:
    return json.dumps({"tool_input": {"command": command}, "cwd": "/work/clone"})


@pytest.mark.parametrize(
    ("stdin", "denied_for"),
    [(payload("ls"), None), (payload("sudo ls"), "sudo"), ("not json", "")],
)
def test_cli(
    stdin: str,
    denied_for: str | None,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    monkeypatch.setattr("sys.stdin", io.StringIO(stdin))
    cli.main()
    out = capsys.readouterr().out
    if denied_for is None:
        assert out == ""
        return
    output = json.loads(out)["hookSpecificOutput"]
    assert output["hookEventName"] == "PreToolUse"
    assert output["permissionDecision"] == "deny"
    assert denied_for in output["permissionDecisionReason"]
