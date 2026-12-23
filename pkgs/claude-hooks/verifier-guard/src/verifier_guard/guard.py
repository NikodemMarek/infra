import os
import re
from collections.abc import Iterator, Sequence
from dataclasses import dataclass, replace
from itertools import dropwhile, takewhile

from verifier_guard import shell
from verifier_guard.shell import Feed, Stdin

TMP_HINT = "Only paths strictly below /tmp may be written or removed"
ABSOLUTE_HINT = "Use an absolute path below /tmp"
KILL_HINT = "Start and stop the process in one command with kill $! or use timeout"
PIPE_HINT = "Write the script to a file below /tmp and run that"

FORBIDDEN = r"sudo|su|mkfs(\..*)?|shutdown|reboot|chown|pkill|killall|systemctl|crontab"
DEVICES = r"/dev/(null|stdout|stderr|tty|fd/\d+|(tcp|udp)/(?!\.\.?/)[^/]+/[^/]+)"
OWN_PROCESSES = r"( -[sn] \S+| -\w+)?( (%\d+|\$!|\$\(jobs -p\)))+"
NO_VALUES = r"(?!)"
VALUE_OPTIONS = (
    r"-[CcR]|--(repo|repository|hostname|git-dir|work-tree|config|manifest-path|color)"
)

OPTIONS = r"(-\S+ )*"
GIT_MUTATIONS = (
    "push|commit|reset|checkout|switch|restore|clean|rebase|merge|cherry-pick|revert"
    "|stash|tag|am|apply|rm|mv|add|config"
)
FORGE_VERBS = "create|merge|close|delete|approve|note|update|run|retry|cancel"
RULES = {
    "git": rf"{OPTIONS}(({GIT_MUTATIONS}) |branch (\S+ )*(-[a-zA-Z]*[dD]|--delete) )",
    "jj": rf"{OPTIONS}(git {OPTIONS}push|upload) ",
    "gh|glab": rf"{OPTIONS}\S+ {OPTIONS}({FORGE_VERBS}) ",
    "forge": rf"{OPTIONS}(upload|pr {OPTIONS}(create|edit|close|reopen|review)) ",
    "mvnw?|gradlew?|npm|pnpm|yarn": (
        r"((?!-- )\S+ )*(\S*:|site-)?(deploy|release|publish)([A-Z:-]\S*)? "
    ),
    "cargo": rf"{OPTIONS}(\+\S+ )?{OPTIONS}(deploy|release|publish) ",
}

SHELL_VALUES = r"[-+][^-oO]*[oO]|--rcfile|--init-file"
SSH_VALUES = r"-[^-BbcDEeFIiJLlmOoPpQRSWw]*[BbcDEeFIiJLlmOoPpQRSWw]"
WRAPPERS = {
    "env": r"-[^-uC]*[uC]|--unset|--chdir",
    "command": NO_VALUES,
    "exec": r"-a",
    "nohup": NO_VALUES,
    "setsid": NO_VALUES,
    "stdbuf": r"-[ioe]|--input|--output|--error",
    "nice": r"-n|--adjustment",
    "timeout": r"-[^-sk]*[sk]|--signal|--kill-after",
    "xargs": r"-[^-adEILnPs]*[adEILnPs]",
    "time": r"-[of]",
}
MARKED_COMMANDS = {
    "nix": (r"shell|develop", r"-c|--command"),
    "kubectl": (r"exec", r"--"),
    "devenv": (r"shell", r"--"),
}
IN_PLACE = {
    "sed": r"-[nErsuz]*i.*|--in-place.*",
    "perl": r"-[acnplswWX0-9]*i.*",
    "ruby": r"-[acnplswWy0-9]*i.*",
}
SCRIPT_OPTION = r"(-[nErsuzaclpwWX0-9]*[ef]|--expression=?|--file=?)(.*)"


def block_message(what: str, hint: str = "") -> str:
    advice = f"{hint}. " if hint else ""
    return (
        f"Blocked: {what}. {advice}Report this to the coordinator in your result; "
        "do not reword, split or wrap the command to get past the guard."
    )


class Blocked(Exception):
    def __init__(self, what: str, hint: str = "") -> None:
        super().__init__(block_message(what, hint))


def blocked_reason(command: str, cwd: str) -> str | None:
    try:
        Guard(cwd, moved=False).script(command, None)
    except Blocked as blocked:
        return str(blocked)
    return None


@dataclass(frozen=True)
class Guard:
    cwd: str
    moved: bool

    def script(self, text: str, stdin: Stdin) -> None:
        try:
            commands = shell.parse(text)
        except ValueError as error:
            raise Blocked(f"the command does not parse ({error})") from error
        moves = any(c.argv[:1] in (["cd"], ["pushd"], ["popd"]) for c in commands)
        guard = replace(self, moved=self.moved or moves)
        for command in commands:
            for operator, target in command.outputs:
                if not (operator == ">&" and re.fullmatch(r"\d*-?", target)):
                    guard.write("redirect", target)
            guard.command(command.argv, command.stdin or stdin)

    def command(self, argv: Sequence[str], stdin: Stdin) -> None:
        if not argv:
            return
        name, args = os.path.basename(argv[0]), argv[1:]
        check_name(name, args)
        for path in written_paths(name, args):
            self.write(name, path)
        for inner in inner_commands(name, args):
            self.command(inner, None if name == "xargs" else stdin)
        for text, feed in inner_scripts(name, args, stdin):
            self.script(text, feed)

    def write(self, name: str, path: str) -> None:
        if path.startswith(">(") or name != "rm" and re.fullmatch(DEVICES, path):
            return
        what = f"{name} would change {path!r}"
        full = os.path.expanduser(path)
        if not os.path.isabs(full):
            if self.moved:
                raise Blocked(f"{what}: relative path after cd", ABSOLUTE_HINT)
            full = os.path.join(self.cwd, full)
        parent, leaf = os.path.split(full)
        if name == "rm" and leaf not in ("", ".", ".."):
            target = os.path.join(os.path.realpath(parent), leaf)
        else:
            target = os.path.realpath(full)
        below = os.path.relpath(target, os.path.realpath("/tmp"))
        unsafe = r"[$`]|[][*?.]+(/|$)" if name == "rm" else r"[][*?.]+(/|$)"
        if re.match(r"[$`]", path) or re.match(unsafe, below):
            raise Blocked(what, TMP_HINT)


def check_name(name: str, args: Sequence[str]) -> None:
    if re.fullmatch(FORBIDDEN, name):
        raise Blocked(f"{name} is not allowed")
    words = "".join(re.sub(r"\s", "_", word) + " " for word in without_values(args))
    for names, rule in RULES.items():
        if re.fullmatch(names, name) and re.match(rule, words):
            raise Blocked(f"{name} {' '.join(args)} is not allowed")
    spaced = "".join(f" {arg}" for arg in args)
    if name == "kill" and not re.fullmatch(OWN_PROCESSES, spaced):
        raise Blocked(f"kill{spaced} may stop another process", KILL_HINT)


def without_values(args: Sequence[str]) -> Iterator[str]:
    rest = iter(args)
    for arg in rest:
        if re.fullmatch(VALUE_OPTIONS, arg):
            next(rest, None)
        else:
            yield arg


def operands(args: Sequence[str]) -> Iterator[str]:
    rest = iter(args)
    for arg in rest:
        if arg == "--":
            yield from rest
        elif not arg.startswith("-"):
            yield arg


def written_paths(name: str, args: Sequence[str]) -> Sequence[str]:
    match name:
        case "rm":
            paths = list(operands(args))
            if not paths:
                raise Blocked("rm without a path operand", TMP_HINT)
            return paths
        case "tee":
            return list(operands(args))
        case "chmod":
            return [a for a in args if not re.fullmatch(r"-[Rvfc]+|--.*", a)][1:]
        case "dd":
            return [a.removeprefix("of=") for a in args if a.startswith("of=")]
        case "sed" | "perl" | "ruby":
            if any(re.fullmatch(IN_PLACE[name], arg) for arg in args):
                return edited_paths(args)
    return []


def edited_paths(args: Sequence[str]) -> Sequence[str]:
    paths: list[str] = []
    scripted = False
    rest = iter(args)
    for arg in rest:
        if option := re.fullmatch(SCRIPT_OPTION, arg):
            scripted = True
            if not option[2]:
                next(rest, None)
        elif not arg.startswith("-"):
            paths.append(arg)
    return paths if scripted else paths[1:]


def after_options(
    args: Sequence[str], values: str = NO_VALUES, skipped: str = r"[-+]"
) -> Sequence[str]:
    index = 0
    while index < len(args) and re.match(skipped, args[index]):
        if args[index] == "--":
            return args[index + 1 :]
        index += 2 if re.fullmatch(values, args[index]) else 1
    return args[index:]


def after_marker(args: Sequence[str], marker: str) -> Sequence[str]:
    for index, arg in enumerate(args):
        if re.fullmatch(marker, arg):
            return args[index + 1 :]
    return []


def inner_commands(name: str, args: Sequence[str]) -> Iterator[Sequence[str]]:
    if name in WRAPPERS:
        skipped = r"[-+]|\w+=" if name == "env" else r"[-+]"
        command = after_options(args, WRAPPERS[name], skipped)
        options = args[: len(args) - len(command)]
        if name == "command" and any(re.match(r"-\w*[vV]", o) for o in options):
            return
        if name == "xargs" and not any(re.match(r"-[0oprtx]*I", o) for o in options):
            command = [*command, "$xargs", "$xargs"]
        yield command[1:] if name == "timeout" else command
    elif name == "devenv" and "shell" in args and "--" not in args:
        yield after_options(after_marker(args, "shell"))
    elif name in MARKED_COMMANDS:
        subcommand, marker = MARKED_COMMANDS[name]
        if any(re.fullmatch(subcommand, arg) for arg in args):
            yield after_marker(args, marker)
    elif name == "direnv" and args[:1] == ["exec"]:
        yield args[2:]
    elif name == "find":
        yield from find_commands(args)


def find_commands(args: Sequence[str]) -> Iterator[Sequence[str]]:
    expression = dropwhile(lambda word: word in ("-H", "-L", "-P"), args)
    starts = list(takewhile(lambda word: not re.match(r"[-(!]", word), expression))
    for index, arg in enumerate(args):
        if arg in ("-exec", "-execdir"):
            rest = args[index + 1 :]
            command = list(takewhile(lambda word: word not in (";", "+"), rest))
            for start in starts or ["."]:
                yield [word.replace("{}", start) for word in command]


def inner_scripts(
    name: str, args: Sequence[str], stdin: Stdin
) -> Iterator[tuple[str, Stdin]]:
    match name:
        case "bash" | "sh" | "dash" | "zsh":
            rest = after_options(args, SHELL_VALUES)
            options = args[: len(args) - len(rest)]
            flags = "".join(o[1:] for o in options if re.fullmatch(r"-[a-zA-Z]+", o))
            reads_stdin = "s" in flags or not rest
            if "c" in flags:
                yield from ((text, stdin) for text in rest[:1])
            elif reads_stdin and stdin is Feed.PIPE:
                raise Blocked(f"a pipe into {name} cannot be checked", PIPE_HINT)
            elif reads_stdin and isinstance(stdin, str):
                yield stdin, None
        case "eval":
            yield " ".join(after_options(args)), stdin
        case "trap":
            yield from ((text, stdin) for text in list(operands(args))[:1])
        case "nix-shell":
            texts = after_marker(args, r"--run|--command")
            yield from ((text, stdin) for text in texts[:1])
        case "ssh":
            destination = after_options(args, SSH_VALUES)
            yield " ".join(after_options(destination[1:], SSH_VALUES)), stdin
