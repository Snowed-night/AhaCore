"""Recognise //? only at the start of an actual Rust line comment."""

from __future__ import annotations

from collections import Counter
from dataclasses import dataclass
import re


@dataclass(frozen=True)
class Trigger:
    line: int
    text: str
    item_id: str
    level: int


COMMAND = re.compile(r"//\?([123])?(?:\s+([A-Za-z0-9_]+(?:\.[A-Za-z0-9_]+)*))?\s*")
RAW = re.compile(r'(?:br|cr|r)(#*)"')
CHAR = re.compile(r"'(?:\\.|[^\\'])'")


def triggers(source: str) -> list[Trigger]:
    found = []
    depth = 0
    quoted = False
    raw_end = ""
    for number, text in enumerate(source.split("\n"), 1):
        text = text.rstrip("\r")
        pos = 0
        while pos < len(text):
            if depth:
                if text.startswith("/*", pos):
                    depth += 1
                    pos += 2
                elif text.startswith("*/", pos):
                    depth -= 1
                    pos += 2
                else:
                    pos += 1
            elif raw_end:
                end = text.find(raw_end, pos)
                if end < 0:
                    break
                pos = end + len(raw_end)
                raw_end = ""
            elif quoted:
                if text[pos] == '"':
                    quoted = False
                pos += 2 if text[pos] == "\\" else 1
            elif text.startswith("//", pos):
                if match := COMMAND.fullmatch(text, pos):
                    found.append(Trigger(number, text, match[2] or "", int(match[1] or 1)))
                break
            elif text.startswith("/*", pos):
                depth = 1
                pos += 2
            elif text[pos] == '"':
                quoted = True
                pos += 1
            elif text[pos] == "'" and (char := CHAR.match(text, pos)):
                pos = char.end()  # A double quote in a char literal is not a string opener.
            elif text[pos] in "rbc" and (raw := RAW.match(text, pos)):
                raw_end = '"' + raw[1]
                pos = raw.end()
            else:
                pos += 1
    return found


def added(previous: list[Trigger], current: list[Trigger]) -> list[Trigger]:
    """Match full lines by content and count so unrelated insertions don't retrigger."""
    remaining = Counter(command.text for command in previous)
    changes = []
    for command in current:
        if remaining[command.text]:
            remaining[command.text] -= 1
        else:
            changes.append(command)
    return changes
