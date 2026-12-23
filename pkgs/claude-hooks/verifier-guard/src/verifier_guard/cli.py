import json
import os
import sys

from verifier_guard.guard import block_message, blocked_reason


def main() -> None:
    try:
        request = json.loads(sys.stdin.read())
        cwd = request.get("cwd") or os.getcwd()
        reason = blocked_reason(request["tool_input"]["command"], cwd)
    except Exception as error:  # noqa: BLE001
        reason = block_message(f"the guard failed ({error!r})")
    if reason is None:
        return
    decision = {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": reason,
    }
    print(json.dumps({"hookSpecificOutput": decision}))
