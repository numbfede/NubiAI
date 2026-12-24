"""A pretend NVIDIA for tests/windows.ps1, as unreliable as the real one: the first model never answers, the others
answer and then forget to hang up."""
import json, sys, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_POST(self):
        b = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        text = json.dumps(b["messages"], ensure_ascii=False)
        print(b["model"], len(text), "picture" if "image_url" in text else "", flush=True)
        if b["model"].startswith("qwen"):
            time.sleep(40)
            return
        turn = sum(m["role"] == "user" for m in b["messages"])
        if "latte" in text:
            steps = [{"do": "type", "text": "latte"}, {"do": "done", "text": "Ho scritto latte."}]
        elif "nothing started playing" in text:
            steps = [{"do": "done", "text": "Non ho trovato quella canzone su Spotify."}]
        else:
            steps = [{"do": "done", "text": "Non so."}]
        self.send_response(200)
        self.end_headers()
        out = "\n".join(json.dumps(s) for s in steps)
        for i in range(0, len(out), 12):
            self.wfile.write(b"data: " + json.dumps({"choices": [{"delta": {"content": out[i:i + 12]}}]}).encode() + b"\n\n")
            self.wfile.flush()
            time.sleep(0.03)
        time.sleep(40)

ThreadingHTTPServer(("127.0.0.1", 8099), H).serve_forever()
