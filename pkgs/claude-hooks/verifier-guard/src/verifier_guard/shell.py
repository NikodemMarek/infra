import json
import re
import subprocess
from collections.abc import Iterator
from dataclasses import dataclass
from enum import Enum
from typing import Any


class Feed(Enum):
    PIPE = "pipe"


type Stdin = str | Feed | None
type Node = dict[str, Any]


@dataclass(frozen=True)
class Command:
    argv: list[str]
    outputs: list[tuple[str, str]]
    stdin: Stdin


SHFMT = ["shfmt", "-ln=bash", "--to-json"]
OPERATOR = re.compile(rb"&>>|<<<|<<-|&>|>>|>\||>&|<<|<&|<>|\|&|\|\||&&|[<>|]")
UNQUOTED = r"\\(.)"
DOUBLE_QUOTED = r'\\([$`"\\])'
HEREDOC = r"\\([$`\\])"
VERBATIM = r"(?!)()"


def parse(text: str) -> list[Command]:
    source = text.encode()
    parsed = subprocess.run(SHFMT, input=source, capture_output=True, check=False)
    if parsed.returncode != 0:
        raise ValueError(parsed.stderr.decode(errors="replace").strip())
    return list(walk(json.loads(parsed.stdout), source, None))


def walk(node: object, source: bytes, stdin: Stdin) -> Iterator[Command]:
    if isinstance(node, list):
        for item in node:
            yield from walk(item, source, stdin)
    if not isinstance(node, dict):
        return
    outputs = []
    for redirect in node.get("Redirs", []):
        operator = operator_at(redirect, source)
        target = word(redirect["Word"], source)
        if operator in ("<<", "<<-"):
            stdin = heredoc(redirect, source)
        elif operator == "<<<":
            stdin = target
        elif operator in ("<", "<&"):
            stdin = None
        else:
            outputs.append((operator, target))
    if outputs:
        yield Command([], outputs, stdin)
    if node.get("Type") == "CallExpr":
        yield Command([word(a, source) for a in node.get("Args", [])], [], stdin)
    binary = node.get("Type") == "BinaryCmd"
    piped = binary and operator_at(node, source) in ("|", "|&")
    for key, value in node.items():
        yield from walk(value, source, Feed.PIPE if piped and key == "Y" else stdin)


def operator_at(node: Node, source: bytes) -> str:
    found = OPERATOR.match(source, node["OpPos"].get("Offset", 0))
    return found[0].decode() if found else ""


def span(node: Node, source: bytes) -> str:
    start, end = node["Pos"].get("Offset", 0), node["End"].get("Offset", 0)
    return source[start:end].decode(errors="replace")


def heredoc(redirect: Node, source: bytes) -> str:
    quoted = re.search(r"['\"\\]", span(redirect["Word"], source))
    return word(redirect.get("Hdoc", {}), source, VERBATIM if quoted else HEREDOC)


def word(node: Node, source: bytes, escape: str = UNQUOTED) -> str:
    return "".join(part_text(part, source, escape) for part in node.get("Parts", []))


def part_text(part: Node, source: bytes, escape: str) -> str:
    value: str = part.get("Value", "")
    match part["Type"]:
        case "Lit":
            return re.sub(escape, r"\1", value.replace("\\\n", ""))
        case "SglQuoted" if part.get("Dollar"):
            return value.encode("latin-1", "backslashreplace").decode("unicode_escape")
        case "SglQuoted":
            return value
        case "DblQuoted":
            return word(part, source, DOUBLE_QUOTED)
        case _:
            return span(part, source)
