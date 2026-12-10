import json
import re
import struct
import subprocess
import sys

SEGMENT = r"[A-Za-z0-9._~-]+"
URL = re.compile(
    rf"(https://{SEGMENT}(?:/{SEGMENT})+/-/merge_requests/[0-9]+"
    rf"|https://github\.com/{SEGMENT}/{SEGMENT}/pull/[0-9]+)"
    r"(?:[/?#].*)?",
    re.DOTALL,
)
SCRIPT = (
    'dir=$(jw review "$1") && cd "$dir"'
    ' && export DIRENV_CONFIG="$(mktemp -d -p "${XDG_RUNTIME_DIR:-/tmp}")"'
    " && exec nvim ."
    ' || { printf "\\nPress Enter to close"; read -r _; }'
)


def read_message():
    header = sys.stdin.buffer.read(4)
    if len(header) < 4:
        sys.exit(1)
    (length,) = struct.unpack("=I", header)
    return json.loads(sys.stdin.buffer.read(length))


def reply(message):
    data = json.dumps(message).encode()
    sys.stdout.buffer.write(struct.pack("=I", len(data)) + data)
    sys.stdout.buffer.flush()


def review(message):
    url = message.get("url")
    match = URL.fullmatch(url) if isinstance(url, str) else None
    if not match:
        return {"error": f"not an MR/PR URL: {url}"}
    try:
        subprocess.Popen(
            [
                "uwsm-app",
                "--",
                "alacritty",
                "--title",
                "review",
                "-e",
                "sh",
                "-c",
                SCRIPT,
                "sh",
                match.group(1),
            ],
            start_new_session=True,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    except OSError as e:
        return {"error": f"cannot start uwsm-app: {e}"}
    return {"ok": True}


ACTIONS = {"review": review}


def main():
    message = read_message()
    action = None
    if isinstance(message, dict):
        action = ACTIONS.get(message.get("action"))
    if not action:
        reply({"error": f"unknown action in {message}"})
        return
    reply(action(message))


main()
