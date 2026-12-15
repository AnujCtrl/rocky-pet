#!/usr/bin/env python3
"""GitHub, played by 127.0.0.1, for run.sh: one release with RockyPet.exe and its checksum.

    server.py PORT TAG EXE MODE LOG

MODE is what is wrong with it:
    good        nothing
    tampered    one byte of the exe is not what was published
    cut-off     the exe's connection closes after a third of the promised Content-Length
    short       the same without a Content-Length, so only the published size gives it away
LOG gets one JSON line per request: method, path, headers, status.
"""

import hashlib
import json
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

REPO = "AnujCtrl/rocky-pet"
PORT, TAG, MODE = int(sys.argv[1]), sys.argv[2], sys.argv[4]
EXE = Path(sys.argv[3]).read_bytes()
LOG = Path(sys.argv[5])
SHA256 = hashlib.sha256(EXE).hexdigest()
SUM = f"{SHA256}  RockyPet.exe\n".encode()
ASSETS = {"RockyPet.exe": EXE, "RockyPet.exe.sha256": SUM}
DOWNLOADS = f"/{REPO}/releases/download/{TAG}/"


def release(tag, assets):
    """The fields of the real answer (tests/fixtures/github_releases_live.json) that matter."""
    return {
        "tag_name": tag,
        "draft": False,
        "prerelease": "-" in tag,
        "assets": [
            {
                "name": name,
                "state": "uploaded",
                "size": len(data),
                "digest": "sha256:" + hashlib.sha256(data).hexdigest(),
                "browser_download_url": f"https://github.com/{REPO}/releases/download/{tag}/{name}",
            }
            for name, data in assets.items()
        ],
    }


# Newest first, like GitHub; the old one has to be ignored.
RELEASES = [release(TAG, ASSETS), release("v0.0.1", {"RockyPet.exe": b"MZ", "RockyPet.exe.sha256": b""})]


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        path = self.path
        if path == f"/repos/{REPO}/releases?per_page=30":
            self.answer(200, json.dumps(RELEASES, indent=1).encode(), "application/json")
        elif path.startswith(DOWNLOADS) and path.removeprefix(DOWNLOADS) in ASSETS:
            # GitHub redirects to a storage host with a signed address.
            self.note(302)
            self.send_response(302)
            name = path.removeprefix(DOWNLOADS)
            self.send_header("Location", f"http://127.0.0.1:{PORT}/storage/{name}?sig=secret")
            self.send_header("Content-Length", "0")
            self.end_headers()
        elif path == "/storage/RockyPet.exe.sha256?sig=secret":
            self.answer(200, SUM)
        elif path == "/storage/RockyPet.exe?sig=secret":
            self.exe()
        else:
            self.answer(404, b"no such thing")

    def exe(self):
        if MODE == "tampered":
            middle = len(EXE) // 2
            self.answer(200, EXE[:middle] + bytes([EXE[middle] ^ 1]) + EXE[middle + 1 :])
        elif MODE in ("cut-off", "short"):
            self.note(200)
            self.send_response(200)
            if MODE == "cut-off":
                self.send_header("Content-Length", str(len(EXE)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(EXE[: len(EXE) // 3])
            self.close_connection = True
        else:
            self.answer(200, EXE)

    def answer(self, status, body, kind="application/octet-stream"):
        self.note(status)
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def note(self, status):
        line = {"method": self.command, "path": self.path, "status": status, "headers": dict(self.headers)}
        with LOG.open("a") as log:
            log.write(json.dumps(line) + "\n")

    def log_message(self, *args):
        pass


ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
