#!/usr/bin/env python3
"""Develop the Clutch UI in a normal browser, without rebuilding Tauri.

Serves crates/clutch-ui/ui on http://127.0.0.1:8765 and forwards POST /rpc to the
running clutchd. app.js uses this automatically when it isn't inside Tauri.

    python3 tools/ui-dev-server.py [ui-dir]
"""
import http.server, json, os, socket, sys

UI = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(__file__), "..", "crates", "clutch-ui", "ui")
SOCK = os.path.join(os.environ.get("XDG_RUNTIME_DIR") or f"/tmp/clutch-{os.getuid()}", "clutch.sock")


class Handler(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *a, **k):
        super().__init__(*a, directory=UI, **k)

    def do_POST(self):
        req = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        req["id"] = 1
        with socket.socket(socket.AF_UNIX) as c:
            c.connect(SOCK)
            c.sendall((json.dumps(req) + "\n").encode())
            out = c.makefile().readline().encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(out)

    def log_message(self, *a):
        pass


print("Clutch UI on http://127.0.0.1:8765")
http.server.ThreadingHTTPServer(("127.0.0.1", 8765), Handler).serve_forever()
