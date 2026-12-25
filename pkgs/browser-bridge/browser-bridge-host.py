import json
import re
import struct
import subprocess
import sys
import urllib.request

SERVER = "@dashboardServerUrl@"
DASHBOARD = "@dashboardPublicUrl@"
DASHBOARD_API = f"{SERVER}/api/dashboard"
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


def mr_url(message):
    url = message.get("url")
    match = URL.fullmatch(url) if isinstance(url, str) else None
    return match.group(1) if match else None


def not_mr_url(message):
    return {"error": f"not an MR/PR URL: {message.get('url')}"}


def review(message):
    url = mr_url(message)
    if not url:
        return not_mr_url(message)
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
                url,
            ],
            start_new_session=True,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    except OSError as e:
        return {"error": f"cannot start uwsm-app: {e}"}
    return {"ok": True}


def fetch_dashboard():
    with urllib.request.urlopen(DASHBOARD_API, timeout=2) as response:
        return json.load(response)


def entries(snapshot, key):
    values = snapshot.get(key) if isinstance(snapshot, dict) else None
    if not isinstance(values, list):
        return []
    return [value for value in values if isinstance(value, dict)]


def same_url(candidate, url):
    return (
        isinstance(candidate, str)
        and candidate.rstrip("/").casefold() == url.casefold()
    )


def works_on(session, url):
    mrs = session.get("mrs")
    return isinstance(mrs, list) and any(
        isinstance(mr, dict) and same_url(mr.get("url"), url) for mr in mrs
    )


def sessions_on(snapshot, url):
    own = [s for s in entries(snapshot, "sessions") if works_on(s, url)]
    reviewing = [
        request["session"]
        for request in entries(snapshot, "review_requests")
        if same_url(request.get("url"), url)
        and isinstance(request.get("session"), dict)
    ]
    named = {}
    for session in own + reviewing:
        if isinstance(session.get("name"), str):
            named.setdefault(session["name"], session)
    return list(named.values())


def session_entry(session):
    name = session["name"]
    return {
        "name": name,
        "status": session.get("status"),
        "title": session.get("title"),
        "dashboard": f"{DASHBOARD}/#session-{name}",
    }


def status(message):
    url = mr_url(message)
    if not url:
        return not_mr_url(message)
    try:
        sessions = sessions_on(fetch_dashboard(), url)
        return {"sessions": [session_entry(s) for s in sessions]}
    except (OSError, ValueError) as e:
        return {"error": f"cannot read jw dashboard: {e}"}


ACTIONS = {"review": review, "status": status}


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
