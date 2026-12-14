#!/usr/bin/env python3
"""End-to-end check of the terminal UI, driven through a real pty.

Not part of CI: it needs a built binary and a terminal. Run it after touching
`crates/cli/src/tui` or the daemon event stream:

    cargo build -p aplix-code-cli
    scripts/tui-smoke.py

Two scenarios: a text turn, then a tool call that needs approval (answered with
`y`). It asserts on the rendered screen and on the review-mode guarantee: nothing
is written before the approval.
"""
import fcntl
import json
import os
import pty
import re
import select
import struct
import sys
import tempfile
import termios
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BIN = ROOT / "target/debug/aplix"
ANSI = re.compile(r"\x1b\[[0-9;?]*[a-zA-Z]")


class Session:
    def __init__(self, work: Path, mock: dict, cwd: Path):
        self.work = work
        work.mkdir(parents=True, exist_ok=True)
        script = work / "mock.json"
        script.write_text(json.dumps(mock))
        env = os.environ.copy()
        env.update(
            {
                "TERM": "xterm-256color",
                "APLIX_DATA_DIR": str(work / "data"),
                "APLIX_CONFIG_DIR": str(work / "config"),
                "APLIX_CACHE_DIR": str(work / "cache"),
                "APLIX_MOCK_SCRIPT": str(script),
            }
        )
        os.chdir(cwd)
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.execvpe(
                str(BIN),
                [str(BIN), "--provider", "mock", "--model", "mock", "--mode", "ask"],
                env,
            )
        # A pty has no size until it is told one: the UI would render into 0x0.
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", 32, 110, 0, 0))
        self.raw = b""
        self.pump(4)

    def pump(self, seconds: float) -> None:
        deadline = time.time() + seconds
        while time.time() < deadline:
            ready, _, _ = select.select([self.fd], [], [], 0.1)
            if ready:
                try:
                    chunk = os.read(self.fd, 65536)
                except OSError:
                    return
                if not chunk:
                    return
                self.raw += chunk

    def send(self, data: bytes, wait: float = 3.0) -> None:
        os.write(self.fd, data)
        self.pump(wait)

    def screen(self) -> str:
        # Spaces are emitted as cursor moves, so compare without them.
        return ANSI.sub("", self.raw.decode("utf-8", "replace")).replace(" ", "")

    def close(self) -> int:
        self.send(b"\x03", 1.5)
        self.send(b"\x03", 1.5)
        for _ in range(40):
            pid, status = os.waitpid(self.pid, os.WNOHANG)
            if pid:
                os.close(self.fd)
                return os.waitstatus_to_exitcode(status)
            self.pump(0.1)
        os.close(self.fd)
        _, status = os.waitpid(self.pid, 0)
        return os.waitstatus_to_exitcode(status)


def check(label: str, ok: bool) -> int:
    print(f"{'OK  ' if ok else 'FAIL'} {label}")
    return 0 if ok else 1


def main() -> int:
    if not BIN.is_file():
        print(f"binaire introuvable: {BIN} (cargo build -p aplix-code-cli)", file=sys.stderr)
        return 2
    failed = 0
    work = Path(tempfile.mkdtemp(prefix="aplix-tui-"))
    project = work / "project"
    project.mkdir()

    # 1. A text turn renders in the transcript.
    app = Session(work / "one", {"steps": [{"text": "bonjour, je suis l'agent"}]}, project)
    app.send(b"salut l'agent\r", 5)
    screen = app.screen()
    failed += check("panneau Chat", "Chat" in screen)
    failed += check("barre de statut (pilotage)", "pilotage" in screen)
    failed += check("raccourcis", "Ctrl-Cquitter" in screen)
    failed += check("prompt utilisateur dans le transcript", "salutl'agent" in screen)
    failed += check("texte de l'agent", "bonjour,jesuisl'agent" in screen)
    code = app.close()
    failed += check(f"sortie propre (code {code})", code == 0)

    # 2. A write needs approval: the modal appears, `y` lets it through.
    mock = {
        "steps": [
            {
                "text": "",
                "tool_calls": [
                    {"name": "write", "args": {"path": "note.txt", "content": "écrit par l'agent"}}
                ],
            },
            {"text": "c'est fait"},
        ]
    }
    app = Session(work / "two", mock, project)
    app.send(b"cree note.txt\r", 5)
    screen = app.screen()
    failed += check("modale de permission", "permission" in screen)
    failed += check("cles de la modale", "[a]toujours" in screen)
    failed += check("rien sur disque avant acceptation", not (project / "note.txt").exists())
    app.send(b"y", 5)
    written = (project / "note.txt").read_text() if (project / "note.txt").exists() else ""
    failed += check("le fichier ecrit apres y", written.strip() == "écrit par l'agent")
    code = app.close()
    failed += check(f"sortie propre (code {code})", code == 0)
    if code != 0:
        tail = ANSI.sub("", app.raw.decode("utf-8", "replace"))
        print("--- dernière image:")
        print(tail[-700:])

    print(f"captures: {work}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
