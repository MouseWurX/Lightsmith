# Lightsmith link: a small Blender add-on that lets Lightsmith, on this computer only, run Python in Blender, list the
# scene and take a picture of the 3D view. It speaks MCP (Streamable HTTP, plain JSON) on 127.0.0.1:9878/mcp. Bob's own
# add-on uses 9877, so both can be in one Blender.
# Nothing in it goes online: no update check, no usage counts, no asset stores. It only answers this computer, and
# turns away web pages (any request with a browser Origin, or a Host that isn't this computer).
# brain/src/agent/blender.rs puts it in Blender's add-ons folder and switches it on.
bl_info = {
    "name": "Lightsmith link",
    "author": "MouseWurX",
    "version": (1, 0, 0),
    "blender": (3, 6, 0),
    "location": "Runs by itself while Blender is open",
    "description": "Lets Lightsmith, on this computer only, build in Blender. Nothing goes online.",
    "category": "System",
}

import base64
import contextlib
import hmac
import io
import json
import os
import queue
import tempfile
import threading
import traceback
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import bpy

HOST = "127.0.0.1"
PORT = int(os.environ.get("LIGHTSMITH_BLENDER_PORT", "9878"))
PROTOCOL = "2025-06-18"
# Lightsmith writes a fresh secret here when it installs the add-on and uses it in the address, so no other program on
# this computer can send it code. Empty answers any program on this computer (an add-on copied in by hand).
KEY = ""
_jobs = queue.Queue()
_server = None
_thread = None
_sessions = set()

TOOLS = [
    {"name": "run_blender_code",
     "description": "Run Python code inside Blender (bpy). Whatever it prints comes back. Runs code: it can change anything in the scene.",
     "inputSchema": {"type": "object", "properties": {"code": {"type": "string", "description": "The Python code to run"}}, "required": ["code"]}},
    {"name": "scene_info",
     "description": "List the objects in the open Blender scene: name, type, place, size.",
     "inputSchema": {"type": "object", "properties": {}},
     "annotations": {"readOnlyHint": True}},
    {"name": "viewport_screenshot",
     "description": "A picture of Blender's 3D view as it is now.",
     "inputSchema": {"type": "object", "properties": {}},
     "annotations": {"readOnlyHint": True}},
]


# ---- the tools: always run on Blender's main thread (pump) ----
def _run_code(args):
    code = str(args.get("code", ""))
    out = io.StringIO()
    ns = {"bpy": bpy, "__name__": "__lightsmith__"}
    try:
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            exec(compile(code, "<lightsmith>", "exec"), ns)
    except Exception:
        tb = traceback.format_exc()
        return {"content": [{"type": "text", "text": (out.getvalue() + "\n" + tb).strip()[-20000:]}], "isError": True}
    text = out.getvalue().strip()
    return {"content": [{"type": "text", "text": (text or "Ran with no errors (nothing printed).")[-20000:]}]}


def _scene_info(args):
    sc = bpy.context.scene
    rows = []
    for o in list(sc.objects)[:300]:
        loc = ", ".join("%.3g" % v for v in o.location)
        dim = " x ".join("%.3g" % v for v in o.dimensions)
        rows.append("%s (%s) at %s, size %s" % (o.name, o.type.lower(), loc, dim))
    head = "Scene %s: %d objects%s" % (sc.name, len(sc.objects), "" if len(sc.objects) <= 300 else " (first 300 shown)")
    return {"content": [{"type": "text", "text": "\n".join([head] + rows)}]}


def _screenshot(args):
    if bpy.app.background:
        return {"content": [{"type": "text", "text": "Blender is running without a window, so there is no 3D view to take a picture of."}], "isError": True}
    for win in bpy.context.window_manager.windows:
        for area in win.screen.areas:
            if area.type == "VIEW_3D":
                path = os.path.join(tempfile.gettempdir(), "lightsmith-blender-view-%s.png" % uuid.uuid4().hex[:8])
                try:
                    with bpy.context.temp_override(window=win, area=area):
                        bpy.ops.screen.screenshot_area(filepath=path)
                    with open(path, "rb") as f:
                        data = base64.b64encode(f.read()).decode("ascii")
                finally:
                    try:
                        os.remove(path)
                    except OSError:
                        pass
                return {"content": [{"type": "image", "data": data, "mimeType": "image/png"}]}
    return {"content": [{"type": "text", "text": "No 3D view is open in Blender."}], "isError": True}


_RUN = {"run_blender_code": _run_code, "scene_info": _scene_info, "viewport_screenshot": _screenshot}


def pump():
    """Run waiting jobs on Blender's main thread. A timer calls it while Blender is open."""
    while True:
        try:
            fn, args, box, done = _jobs.get_nowait()
        except queue.Empty:
            break
        try:
            box["result"] = fn(args)
        except Exception:
            box["result"] = {"content": [{"type": "text", "text": traceback.format_exc()[-4000:]}], "isError": True}
        done.set()
    return 0.05


def _on_main(fn, args, timeout=3600):
    box, done = {}, threading.Event()
    _jobs.put((fn, args, box, done))
    if not done.wait(timeout):
        return {"content": [{"type": "text", "text": "Blender was busy and didn't get to it in time."}], "isError": True}
    return box["result"]


# ---- MCP over HTTP ----
def _answer(msg):
    mid = msg.get("id")
    method = msg.get("method", "")
    p = msg.get("params") or {}
    if mid is None:
        return None  # a notification: nothing to answer
    if method == "initialize":
        res = {"protocolVersion": p.get("protocolVersion") or PROTOCOL, "capabilities": {"tools": {}},
               "serverInfo": {"name": "lightsmith-blender-link", "version": "1.0.0"}}
    elif method == "ping":
        res = {}
    elif method == "tools/list":
        res = {"tools": TOOLS}
    elif method == "tools/call":
        fn = _RUN.get(p.get("name"))
        if not fn:
            return {"jsonrpc": "2.0", "id": mid, "error": {"code": -32602, "message": "No tool called %s" % p.get("name")}}
        res = _on_main(fn, p.get("arguments") or {})
    else:
        return {"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": "Method not found"}}
    return {"jsonrpc": "2.0", "id": mid, "result": res}


class _Handler(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def _local(self):
        host = (self.headers.get("Host") or "").split(":")[0].strip("[]").lower()
        origin = self.headers.get("Origin")
        return self.client_address[0] in ("127.0.0.1", "::1") and host in ("127.0.0.1", "localhost", "::1") and not origin

    def _send(self, code, body=None, headers=None):
        data = b"" if body is None else json.dumps(body).encode("utf-8")
        self.send_response(code)
        for k, v in (headers or {}).items():
            self.send_header(k, v)
        if body is not None:
            self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        if data:
            self.wfile.write(data)

    def _path_ok(self):
        want = "/mcp/" + KEY if KEY else "/mcp"
        got = self.path.split("?")[0].rstrip("/")
        return len(got) == len(want) and hmac.compare_digest(got, want)

    def do_POST(self):
        if not self._path_ok():
            return self._send(404)
        if not self._local():
            return self._send(403)
        try:
            n = int(self.headers.get("Content-Length") or 0)
            msg = json.loads(self.rfile.read(n).decode("utf-8"))
        except Exception:
            return self._send(400, {"jsonrpc": "2.0", "id": None, "error": {"code": -32700, "message": "Couldn't read that"}})
        sid = self.headers.get("Mcp-Session-Id")
        extra = {}
        if isinstance(msg, dict) and msg.get("method") == "initialize":
            sid = uuid.uuid4().hex
            _sessions.add(sid)
            extra["Mcp-Session-Id"] = sid
        elif sid and sid not in _sessions:
            return self._send(404)
        msgs = msg if isinstance(msg, list) else [msg]
        replies = [r for r in (_answer(m) for m in msgs if isinstance(m, dict)) if r is not None]
        if not replies:
            return self._send(202, None, extra)
        self._send(200, replies if isinstance(msg, list) else replies[0], extra)

    def do_DELETE(self):
        if not self._local() or not self._path_ok():
            return self._send(403)
        _sessions.discard(self.headers.get("Mcp-Session-Id"))
        self._send(200)

    def do_GET(self):
        self._send(405)


def start():
    global _server, _thread
    if _server:
        return True
    try:
        _server = ThreadingHTTPServer((HOST, PORT), _Handler)
    except OSError as e:
        print("Lightsmith link: port %d is taken (%s); not started." % (PORT, e))
        _server = None
        return False
    _server.daemon_threads = True
    _thread = threading.Thread(target=_server.serve_forever, name="lightsmith-blender-link", daemon=True)
    _thread.start()
    return True


def stop():
    global _server
    if _server:
        _server.shutdown()
        _server.server_close()
        _server = None


def register():
    if bpy.app.background:
        return  # switched on from the command line by Lightsmith's setup: nothing to serve
    start()
    if not bpy.app.timers.is_registered(pump):
        bpy.app.timers.register(pump, persistent=True)


def unregister():
    if bpy.app.timers.is_registered(pump):
        bpy.app.timers.unregister(pump)
    stop()
