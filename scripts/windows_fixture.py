"""Exercise local streaming and file operations with a Windows candidate."""
import http.server
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading


def exercise(exe):
    class Handler(http.server.BaseHTTPRequestHandler):
        def do_POST(self):
            body = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
            if self.path == "/api/show":
                self.send_response(200)
                self.end_headers()
                self.wfile.write(b'{"model_info":{}}')
                return
            last = body["messages"][-1]["content"]
            if len(body["messages"]) == 2:
                content = '{"action":"read","path":"sample.txt"}'
            elif "loopback fixture" in last:
                content = "passed"
            else:
                self.send_error(400)
                return
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            event = {"choices": [{"delta": {"content": content}, "finish_reason": "stop"}]}
            self.wfile.write(("data: " + json.dumps(event) + "\n\ndata: [DONE]\n\n").encode())

    with tempfile.TemporaryDirectory() as d, http.server.HTTPServer(("127.0.0.1", 0), Handler) as server:
        Path(d, "sample.txt").write_text("loopback fixture")
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            env = dict(os.environ, HANASAND_LOCAL_PORT=str(server.server_port), HANASAND_AUTO_UPDATE="0",
                       HOME=d, APPDATA=d, LOCALAPPDATA=d, NO_COLOR="1")
            output = subprocess.check_output([exe, "offline", "ollama", "sample", "-p", "read"],
                                             cwd=d, env=env, text=True, timeout=90)
            if output.strip() != "passed":
                raise RuntimeError("Local action failed")
        finally:
            server.shutdown()
