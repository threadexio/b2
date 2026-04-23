#!/usr/bin/env python3
from __future__ import annotations
import argparse
import os
import string
import re
import sys
import subprocess
from datetime import datetime
from pathlib import Path
from typing import Any, AnyStr, Optional, TypeVar

###############################################################################


class Logger:
    def __init__(self):
        pass

    def log(self, level: str, msg: Any):
        msg = str(msg)
        lines = iter(msg.splitlines())

        indent = len(level) + 1

        try:
            line = next(lines)
            print(f"{level}:", line, sep=" ", file=sys.stderr)
        except StopIteration:
            return

        for line in lines:
            print(" " * indent, line, sep=" ", file=sys.stderr)


LOGGER = Logger()


def info(*args, **kwargs):
    return LOGGER.log("info", *args, **kwargs)


def warn(*args, **kwargs):
    return LOGGER.log("warn", *args, **kwargs)


def error(*args, **kwargs):
    return LOGGER.log("error", *args, **kwargs)


###############################################################################

T = TypeVar("T")


def implies(a: bool, b: bool) -> bool:
    return (not a) or b


def optional_str(cond: bool, s: str) -> str:
    if cond:
        return s
    else:
        return ""


def optional_list(cond: bool, x: T) -> list[T]:
    if cond:
        return [x]
    else:
        return []


def optionals(cond: bool, x: list[T]) -> list[T]:
    if cond:
        return x
    else:
        return []


def render(template: AnyStr, env: dict[str, Any]) -> AnyStr:
    return re.sub(r"\{\{\s*(\w+)\s*\}\}", lambda m: str(env[m.group(1)]), template)


def escape_subvolume(path: AnyStr) -> AnyStr:
    path = path.strip()
    path = path.replace(" ", "_")
    path = path.replace("/", "-")

    while True:
        x = path.replace("--", "-")
        if x != path:
            path = x
        else:
            break

    return path.strip("-")


def check_popen(process: subprocess.Popen, timeout=None) -> subprocess.CompletedProcess:
    status = process.wait(timeout=timeout)
    if status != 0:
        raise subprocess.CalledProcessError(status, process.args)

    return subprocess.CompletedProcess(process.args, status)


class Snapshot:
    name: str
    timestamp: datetime
    level: int

    def __init__(self, name: AnyStr, timestamp: datetime, level: int):
        if level < 0:
            raise ValueError("level cannot be negative")

        self.name = name
        self.timestamp = timestamp
        self.level = level

    def __repr__(self) -> str:
        return f"'{self.__str__()}'"

    def __str__(self) -> str:
        return (
            f"{self.name}.{self.timestamp.isoformat(timespec='seconds')}.l{self.level}"
        )

    @classmethod
    def parse(cls, s: AnyStr):
        try:
            if s.startswith("."):
                raise ValueError("name cannot start with '.'")

            [name, timestamp, level] = s.split(".", 2)

            allowed_name_chars = string.ascii_letters + string.digits + "-_"
            if not all(map(lambda c: c in allowed_name_chars, name)):
                raise ValueError("name can only contain [a-zA-Z0-9-_]")

            timestamp = datetime.fromisoformat(timestamp)

            if not level.startswith("l"):
                raise ValueError(f"level '{level}' must start with 'l'")
            level = int(level[1:])

            return cls(name, timestamp, level)
        except ValueError as e:
            raise ValueError(f"invalid snapshot name: {e}")

    def parent(self, path: Path) -> Optional[Snapshot]:
        def maybe_parse(s: AnyStr) -> Optional[Snapshot]:
            try:
                return Snapshot.parse(s)
            except ValueError:
                return None

        try:
            x = sorted(
                filter(
                    lambda x: x.name == self.name and x.level < self.level,
                    filter(
                        lambda x: x is not None,
                        map(
                            maybe_parse,
                            filter(
                                lambda x: path.joinpath(x).is_dir(),
                                os.listdir(path),
                            ),
                        ),
                    ),
                ),
                key=lambda x: x.timestamp,
                reverse=True,
            )[0]

            if x.level + 1 != self.level:
                return None

            return x
        except IndexError:
            return None


###############################################################################


class Command:
    def name(self) -> str:
        raise NotImplementedError()

    def description(self) -> str:
        raise NotImplementedError()

    def register(self, parser: argparse.ArgumentParser):
        raise NotImplementedError()

    def run(self, args) -> int:
        raise NotImplementedError()


class SnapshotCommand(Command):
    def name(self) -> str:
        return "snapshot"

    def description(self) -> str:
        return "Take a snapshot of a BTRFS subvolume."

    def register(self, parser: argparse.ArgumentParser):
        parser.add_argument(
            "--timestamp",
            type=datetime.fromisoformat,
            help="Specify a custom timestamp.",
            metavar="<iso8601 timestamp>",
            default=datetime.now(),
        )
        parser.add_argument(
            "subvolume",
            type=Path,
            help="Path to the BTRFS subvolume.",
            metavar="<subvolume>",
        )
        parser.add_argument(
            "level",
            type=int,
            help="Level of the snapshot on the differential tree.",
            metavar="<level>",
        )
        parser.add_argument(
            "command",
            type=str,
            nargs="+",
            help="Pipe the snapshot through this command.",
        )

    def run(self, args) -> int:
        timestamp: datetime = args.timestamp
        subvolume: Path = args.subvolume
        level: int = args.level
        command: list[str] = args.command

        timestamp = timestamp.astimezone()

        try:
            subvolume = subvolume.resolve(strict=True)
        except FileNotFoundError:
            error(f"subvolume '{subvolume}' not found")
            return 1

        if level < 0:
            error(f"snapshot level '{level}' should be >= 0")
            return 1

        current = Snapshot(escape_subvolume(str(subvolume)), timestamp, level)

        for i in range(len(command)):
            try:
                command[i] = render(
                    command[i],
                    {
                        "name": current,
                        "subvolume": subvolume,
                        "timestamp": timestamp.isoformat(timespec="seconds"),
                        "level": level,
                    },
                )
            except KeyError as e:
                error(f"cannot render variable {e} from: '{command[i]}'")
                return 1

        snapshot_dir = subvolume.joinpath(".snapshots")

        try:
            os.mkdir(snapshot_dir, mode=0o750)
        except FileExistsError:
            pass
        except Exception as e:
            error(f"cannot create snapshot directory: {e}")
            return 1

        parent = current.parent(snapshot_dir)
        while parent is None and current.level > 0:
            warn(
                f"promoting snapshot from l{current.level} to l{current.level - 1} as no suitable parent was found"
            )
            current.level -= 1
            parent = current.parent(snapshot_dir)

        current_path = snapshot_dir.joinpath(str(current))
        current_temp_path = snapshot_dir.joinpath("." + str(current))
        parent_path = snapshot_dir.joinpath(str(parent)) if parent is not None else None

        if current_path.exists():
            error(f"snapshot path '{current_path}' is obstructed by something else")
            return 1

        info(
            f"snapshotting to {current_temp_path}...\n{optional_str(parent_path is not None, f'  - with parent {parent_path}')}"
        )
        try:
            subprocess.run(
                [
                    "btrfs",
                    "subvolume",
                    "snapshot",
                    "-r",
                    str(subvolume),
                    str(current_temp_path),
                ],
                check=True,
            )
        except subprocess.CalledProcessError:
            error(f"could not take the snapshot '{current_temp_path}' of '{subvolume}'")
            return 1

        info(f"sending snapshot to '{command[0]}'...")

        btrfs_send = subprocess.Popen(
            ["btrfs", "send"]
            + optionals(parent_path is not None, ["-p", str(parent_path)])
            + [str(current_temp_path)],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )

        program = subprocess.Popen(
            command,
            stdin=btrfs_send.stdout,
        )

        try:
            check_popen(btrfs_send)
            check_popen(program)
        except subprocess.CalledProcessError:
            error(f"could not send snapshot to '{command[0]}'")
            return 1

        try:
            current_temp_path.rename(current_path)
        except Exception as e:
            error(f"""could not move snapshot: {e}

        The snapshot was reported to have been handled correctly by '{command[0]}'
        though we could not move it to its proper location.
        """)
            return 1

        return 0


###############################################################################


def main() -> int:
    parser = argparse.ArgumentParser(
        prog="b2",
        description="An incremental backup system based on BTRFS subvolumes.",
        add_help=True,
    )

    commands = [SnapshotCommand()]
    subparsers = parser.add_subparsers(dest="subcommand", required=True)
    for command in commands:
        p = subparsers.add_parser(command.name(), description=command.description())
        command.register(p)

    args = parser.parse_args()

    for command in commands:
        if args.subcommand == command.name():
            return command.run(args)

    raise AssertionError("argparse should have produced a valid command")


if __name__ == "__main__":
    sys.exit(main())
