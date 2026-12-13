#!/usr/bin/env python3
"""A viewer of a Linux node, as `ssh <host> horadric node --stdio` gives one.

`first`: hello, the list (the fake session posted to the port and the
shell started with `horadric new`), then the shell attached, typed into
and read back. `again`, after the node was restarted: the same shell,
attached again from its host, replays what it printed, and ends.
"""
import json
import os
import select
import struct
import subprocess
import sys
import time

PREAMBLE = b"\x00horadric-node 1\n"


class Link:
    def __init__(self, binary):
        self.p = subprocess.Popen(
            [binary, "node", "--stdio"], stdin=subprocess.PIPE, stdout=subprocess.PIPE
        )
        self.buf = b""
        self.started = False
        # Every message after hello carries the hello's `s` and a count
        # that grows, the relay's replay guard, which a node keeps too.
        self.s = None
        self.n = 0

    def send(self, msg):
        if self.s is not None:
            self.n += 1
            msg = dict(msg, s=self.s, n=self.n)
        data = json.dumps(msg).encode()
        self.p.stdin.write(struct.pack(">I", len(data)) + data)
        self.p.stdin.flush()

    def _frame(self):
        if not self.started:
            at = self.buf.find(PREAMBLE)
            if at < 0:
                return None
            self.buf = self.buf[at + len(PREAMBLE):]
            self.started = True
        if len(self.buf) < 4:
            return None
        n = struct.unpack(">I", self.buf[:4])[0]
        if len(self.buf) < 4 + n:
            return None
        frame, self.buf = self.buf[4:4 + n], self.buf[4 + n:]
        return json.loads(frame)

    def until(self, what, pred, timeout=15):
        deadline = time.time() + timeout
        while True:
            msg = self._frame()
            if msg is not None:
                print("<-", json.dumps(msg)[:200])
                if pred(msg):
                    return msg
                continue
            left = deadline - time.time()
            if left <= 0:
                sys.exit(f"FAIL: no {what} within {timeout}s")
            ready, _, _ = select.select([self.p.stdout], [], [], left)
            if ready:
                chunk = os.read(self.p.stdout.fileno(), 65536)
                if not chunk:
                    sys.exit(f"FAIL: --stdio ended before {what}")
                self.buf += chunk

    def close(self):
        self.p.stdin.close()
        self.p.wait(timeout=5)


def b64(s):
    import base64

    return base64.urlsafe_b64decode(s + "=" * (-len(s) % 4))


def apart(link, project):
    """A session of a node whose sessions are another user's: its changes,
    a diff and its project's tree, which the node reads through the
    wrappers. The caller looks whether anything the repository names ran."""
    row = link.until(
        "the registered session",
        lambda m: m["t"] == "sessions" and any(r["name"] == "fsm" for r in m["list"]),
    )
    sid = next(r for r in row["list"] if r["name"] == "fsm")["id"]
    link.send({"t": "changes", "id": sid})
    changes = link.until("its changes", lambda m: m["t"] in ("changes", "error"))
    paths = sorted(f["path"] for f in changes.get("files", []))
    if paths != ["a.txt", "b.txt"]:
        sys.exit(f"FAIL: changes {changes}")
    for path, line in (("a.txt", "+two"), ("b.txt", "+new")):
        link.send({"t": "diff", "id": sid, "path": path})
        d = link.until(f"the diff of {path}", lambda m: m["t"] in ("diff", "error"))
        if line not in d.get("text", ""):
            sys.exit(f"FAIL: diff of {path}: {d}")
    link.send({"t": "tree", "project": project})
    tree = link.until("the tree", lambda m: m["t"] in ("tree", "error"))
    if "a.txt" not in tree.get("files", []) or ["a.txt", "M"] not in tree.get("changes", []):
        sys.exit(f"FAIL: tree {tree}")
    link.send({"t": "read", "project": project, "path": "a.txt"})
    read = link.until("a file", lambda m: m["t"] == "file" or m.get("for") == "read")
    if read.get("text", "").strip() != "two":
        sys.exit(f"FAIL: read {read}")
    link.close()
    print("OK: apart")


def project(link, work):
    """A controller registers projects on a bot whose sessions are another
    user's: a GitHub remote the node copies (the smoke maps GitHub to a
    bare repository on this disk), one it has no access to, one that is
    not GitHub's, and a name taken by another repository."""
    url = "https://github.com/acme/widgets.git"

    def answer(name):
        return lambda m: (m["t"] == "bot_projected" and m["name"] == name) or (
            m["t"] == "error" and m.get("for") == "bot_project" and m.get("name") == name
        )

    def listed(name, mirror):
        return lambda m: m["t"] == "tasks" and any(
            p["name"] == name and p["mirror"] == mirror for p in m.get("projects", [])
        )

    def both(what, first, second, timeout=60):
        """The answer and the list that shows it, in whichever order."""
        got = {}

        def pred(m):
            for k, f in (("a", first), ("b", second)):
                if k not in got and f(m):
                    got[k] = m
            return len(got) == 2

        link.until(what, pred, timeout=timeout)
        return got["a"]

    link.send({"t": "bot_project", "name": "widgets", "url": url})
    got = both("the project registered and copied", answer("widgets"), listed("widgets", "ready"))
    if got != {"t": "bot_projected", "name": "widgets", "url": url,
               "project": f"{work}/widgets", "ok": True}:
        sys.exit(f"FAIL: bot_project {got}")
    # The same again is answered again; another repository under the
    # name is refused.
    link.send({"t": "bot_project", "name": "widgets", "url": "git@github.com:acme/widgets"})
    got = link.until("the project again", answer("widgets"), timeout=60)
    if got["t"] != "bot_projected":
        sys.exit(f"FAIL: the same project again {got}")
    link.send({"t": "bot_project", "name": "widgets", "url": "https://github.com/globex/widgets"})
    got = link.until("another repository refused", answer("widgets"))
    if got["t"] != "error" or "already" not in got["text"]:
        sys.exit(f"FAIL: another repository under a name {got}")
    link.send({"t": "bot_project", "name": "local", "url": "/srv/local.git"})
    got = link.until("a path refused", answer("local"))
    if got["t"] != "error" or "not a GitHub remote" not in got["text"]:
        sys.exit(f"FAIL: a path as a remote {got}")
    link.send({"t": "bot_project", "name": "secret", "url": "https://github.com/acme/secret.git"})
    got = both("a repository out of reach", answer("secret"), listed("secret", "failed"))
    if got["t"] != "error" or ("could not copy" not in got["text"] and "no access" not in got["text"]):
        sys.exit(f"FAIL: a repository out of reach {got}")
    link.close()
    print("OK: project")


def main():
    binary, mode = sys.argv[1], sys.argv[2]
    link = Link(binary)
    link.send({"t": "hello", "v": 3, "kind": "brother"})
    hello = link.until("hello", lambda m: m["t"] == "hello")
    if hello["v"] != 3 or not hello.get("brother") or hello.get("control") is not True:
        sys.exit(f"FAIL: hello {hello}")
    link.s = hello["s"]
    if mode == "apart":
        return apart(link, sys.argv[3])
    if mode == "project":
        return project(link, sys.argv[3])

    # A host attached again after a restart is listed under its id,
    # which `horadric new` made from the name.
    def is_shell(r):
        return r.get("hosted") and (r["name"] == "shell" or r["id"].startswith("shell-"))

    def listed(m):
        if m["t"] != "sessions":
            return False
        return any(r["name"] == "fake" for r in m["list"]) and any(map(is_shell, m["list"]))

    rows = link.until("a list with both sessions", listed)["list"]
    shell = next(r for r in rows if is_shell(r))
    fake = next(r for r in rows if r["name"] == "fake")
    if mode == "first" and fake["phase"] != "working":
        sys.exit(f"FAIL: the fake session is {fake['phase']}, not working")
    sid = shell["id"]

    link.send({"t": "attach", "id": sid, "cols": 100, "rows": 30})
    link.until("a size", lambda m: m["t"] == "size" and m["id"] == sid)
    seen = bytearray()

    def took(m):
        if m["t"] == "out" and m["id"] == sid:
            seen.extend(b64(m["b64"]))
            return True
        return False

    link.until("a replay", lambda m: took(m) and m.get("reset"))

    def shows(text):
        return lambda m: (took(m) or True) and text in seen

    if mode == "first":
        # Typed as one line; the shell prints the sum, never the words.
        link.send({"t": "input", "id": sid, "data": "echo SMOKE-$((6*7))\r"})
        link.until("the shell's answer", shows(b"SMOKE-42"))
    else:
        link.until("the replay of the first run", shows(b"SMOKE-42"))
        link.send({"t": "input", "id": sid, "data": "exit\r"})
        link.until(
            "the end of the shell",
            lambda m: m["t"] == "error" and m.get("id") == sid,
        )
    link.close()
    print(f"OK: {mode}")


main()
