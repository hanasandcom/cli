"""Local draft transport for the Rust handoff test."""
import time
import json
import re
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import parse_qs, unquote, urlsplit

CHUNK = 393216
KEY = re.compile(r"[A-Za-z0-9_-]{1,128}")
TOKEN = "Bearer fixture-user"
CHATS = {"new", "test-chat"}


def units(text):
    return len(text.encode("utf-16-le", "surrogatepass")) // 2


def valid_ref(ref):
    return (isinstance(ref, dict) and isinstance(ref.get("id"), str) and KEY.fullmatch(ref["id"])
            and isinstance(ref.get("name"), str) and 0 < units(ref["name"]) <= 255
            and not re.search(r"[\x00-\x1f]", ref["name"])
            and isinstance(ref.get("type"), str) and re.fullmatch(r"[\w.+/-]{0,128}", ref["type"], re.ASCII)
            and type(ref.get("parts")) is int and 1 <= ref["parts"] <= 512)


class Store:
    def __init__(self):
        self.parts = {}
        self.revision = ""
        self.body = {"text": "", "files": []}

    def call(self, query, payload):
        if "file" in query:
            try:
                part = int(query["part"])
            except (KeyError, ValueError):
                return 400, {}
            if not KEY.fullmatch(query["file"]) or not 0 <= part < 512:
                return 400, {}
            key = query["file"], part
            if payload is None:
                return (200, {"data": self.parts[key][0]}) if key in self.parts else (404, {})
            data = payload.get("data")
            if not isinstance(data, str) or len(data) > CHUNK or not re.fullmatch(r"[A-Za-z0-9+/]*={0,2}", data):
                return 400, {}
            if key in self.parts and self.parts[key][0] != data:
                return 409, {}
            self.parts[key] = data, time.monotonic()
            return 200, {"ok": True}
        if payload is None:
            result = {"revision": self.revision}
            if query.get("since") != self.revision:
                result["body"] = self.body
            return 200, result
        base, rev, text, files = (payload.get(k) for k in ("base", "revision", "text", "files"))
        if (not isinstance(base, str) or not isinstance(rev, str) or not KEY.fullmatch(rev) or rev == base
                or not isinstance(text, str) or units(text) > 200000 or not isinstance(files, list)
                or len(files) > 100 or not all(map(valid_ref, files))):
            return 400, {}
        if rev == self.revision:
            return 200, {"revision": rev}
        if base != self.revision or any((f["id"], i) not in self.parts for f in files for i in range(f["parts"])):
            return 409, {"error": "Draft changed on another device."}
        old = {f["id"] for f in self.body["files"]}
        keep = {f["id"] for f in files}
        for key, (_, touched) in list(self.parts.items()):
            if key[0] not in keep and (key[0] in old or time.monotonic() - touched > 86400):
                del self.parts[key]
        self.revision = rev
        self.body = {"text": text, "files": [{k: f[k] for k in ("id", "name", "type", "parts")} for f in files]}
        return 200, {"revision": rev}


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def request_draft(self):
        url = urlsplit(self.path)
        match = re.fullmatch(r"/api/ai/conversations/([^/]+)/draft", url.path)
        if not match:
            return 404, {}
        owner = self.headers.get("Authorization")
        if owner not in (TOKEN, "Bearer fixture-other"):
            return 401, {}
        chat = unquote(match[1])
        if chat not in CHATS:
            return 404, {}
        payload = None
        if self.command == "PUT":
            try:
                size = int(self.headers.get("Content-Length", "0"))
                if not 0 < size <= 2_000_000:
                    return 400, {}
                payload = json.loads(self.rfile.read(size))
                if not isinstance(payload, dict):
                    return 400, {}
            except (ValueError, UnicodeError):
                return 400, {}
        store = self.server.stores.setdefault((owner, chat), Store())
        query = {k: v[-1] for k, v in parse_qs(url.query, keep_blank_values=True).items()}
        return store.call(query, payload)

    def do_GET(self):
        status, body = self.request_draft()
        data = json.dumps(body, separators=(",", ":")).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Cache-Control", "private, no-store")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    do_PUT = do_GET



with HTTPServer(("127.0.0.1", 0), Handler) as server:
    server.stores = {}
    print(f"http://127.0.0.1:{server.server_port}/api", flush=True)
    server.serve_forever()
