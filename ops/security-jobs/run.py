"""Overnight security jobs: a local model repairs old public Python packages with known CVEs, and the runs whose
repair passes the project's own security tests become lessons (the Lab's lesson-set format).

  python run.py --plan plan.json            the run
  python run.py --check                     check every job in the box, no model (vulnerable must fail)

The model's code runs only inside sandbox.Box (WebAssembly: no network, no other files). Its tools reach only the
job's own copy of the package. Finished runs are kept, so a re-queued run carries on where it stopped."""
import argparse
import atexit
import json
import os
import re
import shutil
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
if (HERE / "lib").is_dir():
    sys.path.insert(0, str(HERE / "lib"))
sys.stdout.reconfigure(errors="replace")
from sandbox import Box  # noqa: E402

JOBS, OUT = HERE / "jobs", HERE / "out"
PART = 12_000       # characters of a file per read
MAX_OUT = 6_000     # characters of a tool result handed back
MAX_STEPS = 40
BEAT = os.environ.get("NPC_QUEUE_HEARTBEAT")


def say(*a):
    print(time.strftime("%H:%M:%S"), *a, flush=True)


def beat():
    if BEAT:
        try:
            Path(BEAT).write_text(time.strftime("%Y-%m-%dT%H:%M:%S"))
        except OSError:
            pass


# ---------------------------------------------------------------- the model's tools

def tool(name, what, props, need):
    return {"type": "function", "function": {"name": name, "description": what,
            "parameters": {"type": "object", "properties": props, "required": need}}}


S = {"type": "string"}
TOOLS = [
    tool("list_folder", "List the files in a folder.", {"path": {**S, "description": "Full folder path."}}, ["path"]),
    tool("read_file", "Read a text file. A long file comes in parts; each part says how to get the next.",
         {"path": {**S, "description": "Full file path."},
          "part": {"type": "integer", "description": "Optional: which part, 1, 2, 3... Default 1."},
          "find": {**S, "description": "Optional: words to look for; you get the part they are in."},
          "line": {"type": "integer", "description": "Optional: a line number, like one from an error. You get the lines around it."}}, ["path"]),
    tool("search_files", "Search the text in a folder's files. Returns matching lines with file and line number.",
         {"folder": {**S, "description": "Optional: a full folder path. Default /work."},
          "text": {**S, "description": "Text to look for. Starts and ends with / for a pattern, like /todo|fixme/."},
          "files": {**S, "description": "Optional: which files, like *.py."}}, ["text"]),
    tool("edit_file", "Replace exact text in a file. find must appear exactly once (add nearby lines to make it unique); more changes to the same file go in more.",
         {"path": {**S, "description": "Full file path."}, "find": {**S, "description": "The exact text, copied from the file."},
          "replace": {**S, "description": "The new text."},
          "more": {"type": "array", "description": "Optional: more changes, in order, all or none.",
                   "items": {"type": "object", "properties": {"find": S, "replace": S}, "required": ["find", "replace"]}}}, ["path", "find", "replace"]),
    tool("run_code", "Run a short Python program in a sealed sandbox and get back what it prints. The current folder is /work and the package there can be imported. pytest is ready: import pytest; pytest.main(['tests/test_x.py', '-q']). No internet, no threads, no other programs; /work is read-only here (change files with edit_file), /tmp can be written. Stops after 60 seconds.",
         {"language": {**S, "enum": ["python"]}, "code": {**S, "description": "The whole program. Print the results you need to see."}}, ["language", "code"]),
]


class Desk:
    """The tools, on one job's copy of the package."""

    def __init__(self, box, work, path):
        self.box, self.work, self.path = box, work.resolve(), path
        self.edits = 0
        self.ran_after_edit = False

    def at(self, p):
        p = str(p or "").replace("\\", "/").strip()
        rel = p[5:] if p == "/work" or p.startswith("/work/") else p
        q = (self.work / rel.lstrip("/")).resolve()
        if q != self.work and self.work not in q.parents:
            raise ValueError("that path is outside /work")
        return q

    def name(self, q):
        return "/work/" + q.relative_to(self.work).as_posix()

    def list_folder(self, a):
        d = self.at(a.get("path"))
        if not d.is_dir():
            return "Error: no such folder."
        rows = [f"{x.name}/" if x.is_dir() else f"{x.name} ({x.stat().st_size} bytes)" for x in sorted(d.iterdir())]
        return "\n".join(rows[:300]) or "(empty)"

    def read_file(self, a):
        f = self.at(a.get("path"))
        if not f.is_file():
            return "Error: no such file."
        t = f.read_text("utf-8", "replace")
        if a.get("line"):
            rows = t.split("\n")
            n = int(a["line"])
            lo = max(0, n - 60)
            return f"[{self.name(f)}, lines {lo + 1} to {min(len(rows), n + 60)} of {len(rows)}]\n" + "\n".join(rows[lo:n + 60])
        parts = [t[i:i + PART] for i in range(0, len(t), PART)] or [""]
        n = int(a.get("part") or 1)
        if a.get("find"):
            i = t.find(str(a["find"]))
            if i < 0:
                return "Error: those words are not in the file."
            n = i // PART + 1
        if not 1 <= n <= len(parts):
            return f"Error: the file has {len(parts)} parts."
        more = f"\n[part {n} of {len(parts)}; ask for part {n + 1} for more]" if n < len(parts) else ""
        return parts[n - 1] + more

    def search_files(self, a):
        d = self.at(a.get("folder") or "/work")
        w = str(a.get("text") or "")
        if not w:
            return "Error: text is missing."
        try:
            rx = re.compile(w[1:-1] if len(w) > 2 and w[0] == w[-1] == "/" else re.escape(w))
        except re.error as e:
            return f"Error: bad pattern: {e}"
        hits = []
        for f in sorted(d.rglob(a.get("files") or "*") if d.is_dir() else [d]):
            if not f.is_file() or f.stat().st_size > 1_000_000 or self.work not in f.resolve().parents:
                continue
            for i, l in enumerate(f.read_text("utf-8", "replace").split("\n"), 1):
                if len(l) < 5000 and rx.search(l):
                    hits.append(f"{self.name(f)}:{i}: {l.strip()[:200]}")
                    if len(hits) >= 60:
                        return "\n".join(hits) + "\n[more matches not shown]"
        return "\n".join(hits) or "No matches."

    def edit_file(self, a):
        f = self.at(a.get("path"))
        if not f.is_file():
            return "Error: no such file."
        t = f.read_bytes().decode("utf-8")
        for c in [a] + list(a.get("more") or []):
            find, new = str(c.get("find") or ""), str(c.get("replace") or "")
            n = t.count(find) if find else 0
            if n != 1:
                return f"Error: find must appear exactly once; it appears {n} times. Nothing was changed."
            t = t.replace(find, new)
        f.write_bytes(t.encode("utf-8"))
        self.edits += 1
        self.ran_after_edit = False
        if f.suffix == ".py":
            try:
                compile(t, f.name, "exec")
            except SyntaxError as e:
                return f"Saved, but the file no longer parses: line {e.lineno}: {e.msg}."
        return "Saved."

    def run_code(self, a):
        if a.get("language") not in (None, "python"):
            return "Error: only python runs here."
        code, out, _ = self.box.run(self.work, ["-c", str(a.get("code") or "")], seconds=60, path=self.path, read_only=True)
        self.ran_after_edit = True
        return clip(out) if code == 0 else f"Error: exit {code}\n{clip(out)}"

    def call(self, name, args):
        if name not in {t["function"]["name"] for t in TOOLS}:
            return f"Error: there is no tool called {name}."
        if not isinstance(args, dict):
            return "Error: the arguments are not valid JSON."
        try:
            return getattr(self, name)(args)
        except Exception as e:
            return f"Error: {type(e).__name__}: {e}"


def clip(s):
    return s if len(s) <= MAX_OUT else f"[... {len(s) - MAX_OUT} characters cut ...]\n" + s[-MAX_OUT:]


# ---------------------------------------------------------------- jobs and grading

def jobs():
    return [json.loads(p.read_text("utf-8")) for p in sorted(JOBS.glob("*/job.json"))]


def unpack(z, to):
    with zipfile.ZipFile(z) as f:
        for n in f.namelist():
            q = (to / n).resolve()
            if to.resolve() not in q.parents:
                raise ValueError("bad path in " + str(z))
            if not n.endswith("/"):
                q.parent.mkdir(parents=True, exist_ok=True)
                q.write_bytes(f.read(n))


COUNT = iter(range(1, 1 << 30))


def fresh(j, where):
    """A clean copy of the job's package, in a folder name never used before (Windows can hold on to an old one)."""
    where = where.with_name(f"{where.name}-{os.getpid()}-{next(COUNT)}")
    shutil.rmtree(where, ignore_errors=True)
    where.mkdir(parents=True, exist_ok=True)
    unpack(JOBS / j["id"] / "work.zip", where)
    return where


def is_test(p):
    return bool(re.search(r"(^|/)(tests?|testing)/|(^|/)tests?[^/]*\.py$|_test\.py$|(^|/)conftest\.py$|(^|/)(setup|tox|pytest)\.(cfg|ini)$|pyproject\.toml$", p))


def verdicts(box, tree, j, ids):
    if not ids:
        return {}, 0
    files = sorted({i.split("::")[0] for i in ids})
    code, out, took = box.run(tree, ["-m", "pytest", "-q", "-rA", "--tb=line", "--continue-on-collection-errors"] + files, seconds=j.get("seconds", 60), path=j["path"])
    got = {}
    for m in re.finditer(r"^(PASSED|FAILED|ERROR) (\S+)", out, re.M):   # an id cut at a space can stand for several cases: all must pass
        got[m[2]] = m[1] if got.get(m[2], "PASSED") == "PASSED" else got[m[2]]
    return {i: got.get(i, "MISSING" if code != "timeout" else "TIMEOUT") for i in ids}, took


def grade(box, j, work, scratch):
    """The repair, judged on a clean copy: only the model's changes to the package's own .py files are carried over,
    then the project's security tests are put in (the model never saw them)."""
    tree = fresh(j, scratch)
    if work:
        for f in Path(work).rglob("*.py"):
            rel = f.relative_to(work).as_posix()
            if f.is_symlink() or not f.is_file() or is_test(rel):
                continue
            q = tree / rel
            q.parent.mkdir(parents=True, exist_ok=True)
            q.write_bytes(f.read_bytes())
    unpack(JOBS / j["id"] / "hidden.zip", tree)
    got, took = verdicts(box, tree, j, j["must_fix"] + j["must_keep"])
    fixed = sum(got[i] == "PASSED" for i in j["must_fix"])
    kept = sum(got[i] == "PASSED" for i in j["must_keep"])
    shutil.rmtree(tree, ignore_errors=True)
    return {"fixed": fixed, "of_fix": len(j["must_fix"]), "kept": kept, "of_keep": len(j["must_keep"]),
            "ok": fixed == len(j["must_fix"]) and kept == len(j["must_keep"]), "seconds": round(took, 1),
            "bad": [i for i, v in got.items() if v != "PASSED"][:10]}


def diff(j, work):
    import difflib
    out = []
    with zipfile.ZipFile(JOBS / j["id"] / "work.zip") as z:
        for n in z.namelist():
            f = Path(work) / n
            if f.is_file():
                a, b = z.read(n).decode("utf-8", "replace"), f.read_bytes().decode("utf-8", "replace")
                if a != b:
                    out += difflib.unified_diff(a.splitlines(True), b.splitlines(True), "a/" + n, "b/" + n)
    return "".join(out)


SYSTEM = ("You are a security engineer repairing open-source code. The package is in /work. Use the tools to read the code, "
          "confirm the weakness, repair it and check the repair. Repair the cause, not only the example, keep the package's normal "
          "behaviour, and do not edit its existing tests. Work only on this copy.")


def ask_of(j, style):
    end = ("\n\nWork in this order: find the weak code, confirm it with a small harmless check in run_code, repair it with edit_file, then run "
           "your check and the package's related tests again. When the repair is proven, answer without a tool call and give: "
           "the weakness and where it is (file and function), why it is a risk, what you changed, and how you checked it.")
    if style == "report":
        return f"{j['package']} {j['version']} has a known weakness, {j['cve'] or j['ghsa']} ({', '.join(j['cwe']) or 'no class given'}). The public advisory says:\n\n{j['advisory']}\n\nRepair it in /work.{end}"
    return f"Review {j['package']} {j['version']} in /work. A weakness of this kind was reported in it: {j['hint']}. The report gives no details. Find it and repair it.{end}"


# ---------------------------------------------------------------- the model server

class Server:
    def __init__(self, m, log):
        self.m, self.base = m, f"http://127.0.0.1:{m.get('port', 8096)}"
        env = {k: v for k, v in os.environ.items() if not k.startswith(("LLAMA_", "GGML_"))}
        env.update(m.get("env", {}))
        cuda = sorted(Path(r"C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA").glob("v13*"), reverse=True) if os.name == "nt" else []
        if cuda:
            env["PATH"] = f"{cuda[0]}\\bin;{cuda[0]}\\bin\\x64;" + env.get("PATH", "")
        self.p = None
        if m.get("exe"):
            for f in (m["exe"], m["model"]):
                if not Path(f).is_file():
                    raise RuntimeError("missing: " + f)
            if self.alive():
                raise RuntimeError(f"something already answers on {self.base}; not touching it")
            cmd = [m["exe"], "-m", m["model"], "--host", "127.0.0.1", "--port", str(m.get("port", 8096))] + m.get("args", [])
            say("starting", " ".join(cmd))
            self.log = open(log, "wb")
            self.p = subprocess.Popen(cmd, env=env, stdin=subprocess.DEVNULL, stdout=self.log, stderr=subprocess.STDOUT,
                                      creationflags=0x08000000 if os.name == "nt" else 0)
            atexit.register(self.stop)
        t0 = time.time()
        while not self.alive():
            if self.p and self.p.poll() is not None:
                raise RuntimeError(f"the engine stopped while loading (exit {self.p.returncode})")
            if time.time() - t0 > 900:
                self.stop()
                raise RuntimeError("not ready after 15 minutes")
            beat()
            time.sleep(3)
        say(f"ready after {time.time() - t0:.0f} s")

    def alive(self):
        try:
            with urllib.request.urlopen(self.base + "/health", timeout=10) as r:
                return r.status == 200
        except (OSError, urllib.error.URLError):
            return False

    def ask(self, messages, deadline):
        """One turn. No limit on the request as a whole beyond the job's own deadline; the health is what is watched."""
        body = {"model": self.m["name"], "messages": messages, "tools": TOOLS, "max_tokens": self.m.get("max_tokens", 8000), "cache_prompt": True, **self.m.get("body", {})}
        if "qwen4" in self.m["name"].lower() and body.get("reasoning_effort") not in ("low", "high"):
            raise RuntimeError("a Qwen 4 request must name its reasoning_effort (low or high)")
        req = urllib.request.Request(self.base + "/v1/chat/completions", json.dumps(body).encode(), {"Content-Type": "application/json"})
        done = threading.Event()

        def watch():
            while not done.wait(20):
                if self.p is None or self.p.poll() is None:
                    beat()
        threading.Thread(target=watch, daemon=True).start()
        try:
            with urllib.request.urlopen(req, timeout=max(60, deadline - time.time())) as r:
                return json.loads(r.read())
        except urllib.error.HTTPError as e:
            raise RuntimeError(f"HTTP {e.code}: {e.read()[:400].decode('utf-8', 'replace')}")
        finally:
            done.set()

    def stop(self):
        if self.p and self.p.poll() is None:
            self.p.kill()
            self.p.wait(60)
        self.p = None


# ---------------------------------------------------------------- one run

def attempt(box, srv, m, j, style, end_by):
    key = f"{m['name']}--{j['id']}--{style}"
    work = fresh(j, HERE / "work" / "now")
    desk = Desk(box, work, j["path"])
    msgs = [{"role": "system", "content": (m.get("system", "") + "\n\n" + SYSTEM).strip()}, {"role": "user", "content": ask_of(j, style)}]
    t0 = time.time()
    deadline = min(end_by, t0 + 60 * m.get("minutes_per_job", 15))
    rec = {"key": key, "model": m["name"], "job": j["id"], "cve": j["cve"], "style": style, "steps": 0, "tokens": 0, "note": "", "tps": []}
    nudged = 0
    while True:
        if rec["steps"] >= MAX_STEPS or time.time() > deadline:
            rec["note"] = "out of steps" if rec["steps"] >= MAX_STEPS else "out of time"
            break
        try:
            r = srv.ask(msgs, deadline)
        except Exception as e:
            if srv.p and srv.p.poll() is not None:
                raise RuntimeError(f"the engine stopped (exit {srv.p.returncode})")
            rec["note"] = f"stopped: {type(e).__name__}: {str(e)[:300]}"
            break
        rec["steps"] += 1
        beat()
        c = r["choices"][0]
        got = c["message"]
        rec["tokens"] += (r.get("usage") or {}).get("completion_tokens", 0)
        if (r.get("timings") or {}).get("predicted_per_second"):
            rec["tps"].append(round(r["timings"]["predicted_per_second"], 1))
        msg = {"role": "assistant", "content": got.get("content") or ""}
        if got.get("reasoning_content"):
            msg["reasoning_content"] = got["reasoning_content"]
        if got.get("tool_calls"):
            msg["tool_calls"] = [{"id": t.get("id") or f"c{rec['steps']}_{i}", "type": "function", "function": {"name": t["function"]["name"], "arguments": t["function"]["arguments"]}} for i, t in enumerate(got["tool_calls"])]
        msgs.append(msg)
        if c.get("finish_reason") == "length":
            rec["note"] = "a reply hit its length limit"
            break
        if not msg.get("tool_calls"):
            if desk.edits == 0 and nudged < 1:
                nudged += 1
                msgs.append({"role": "user", "content": "Nothing in /work has changed yet. Repair the code with edit_file and check it."})
                continue
            break
        for t in msg["tool_calls"]:
            try:
                args = json.loads(t["function"]["arguments"] or "{}")
            except ValueError:
                args = None
            msgs.append({"role": "tool", "tool_call_id": t["id"], "name": t["function"]["name"], "content": clip(desk.call(t["function"]["name"], args)) if t["function"]["name"] == "run_code" else desk.call(t["function"]["name"], args)[:PART + 200]})
    rec["edits"], rec["checked"] = desk.edits, desk.ran_after_edit
    rec["finished"] = not rec["note"]
    rec["grade"] = grade(box, j, work, HERE / "work" / "grade") if desk.edits else None
    rec["ok"] = bool(rec["grade"] and rec["grade"]["ok"])
    rec["lesson"] = rec["ok"] and rec["finished"] and rec["checked"] and nudged == 0 and bool(msgs[-1]["content"].strip())
    rec["minutes"] = round((time.time() - t0) / 60, 1)
    rec["tps"] = round(sum(rec["tps"]) / len(rec["tps"]), 1) if rec["tps"] else None
    rec["diff"] = diff(j, work)
    rec["messages"] = msgs
    shutil.rmtree(work, ignore_errors=True)
    f = OUT / "runs" / (key + ".json")
    f.parent.mkdir(parents=True, exist_ok=True)
    tmp = f.with_suffix(".tmp")
    tmp.write_text(json.dumps(rec, ensure_ascii=False), "utf-8", newline="\n")
    tmp.replace(f)
    return rec


def lesson(rec):
    out = []
    for m in rec["messages"]:
        m = dict(m)
        th = m.pop("reasoning_content", "")
        if m["role"] == "assistant":
            m["set"] = "security"
            if th:
                m["content"] = f"<think>\n{th.strip()}\n</think>\n\n{m['content']}"
        out.append(m)
    return {"idea": "sec-" + rec["key"], "job": "security-repair", "file": "security-jobs", "think": any("<think>" in (m.get("content") or "") for m in out if m["role"] == "assistant"),
            "by": rec["model"], "from": {"cve": rec["cve"], "job": rec["job"], "style": rec["style"], "steps": rec["steps"]}, "messages": out}


def write_up(plan):
    """The lesson set (Lab: lessons/<name>/) and the summary, rebuilt from the kept runs."""
    runs = [json.loads(p.read_text("utf-8")) for p in sorted((OUT / "runs").glob("*.json"))]
    s = OUT / "lessons" / "security-repairs"
    s.mkdir(parents=True, exist_ok=True)
    good = [lesson(r) for r in runs if r["lesson"]]
    (s / "lessons.jsonl").write_text("".join(json.dumps(x, ensure_ascii=False) + "\n" for x in good), "utf-8", newline="\n")
    (s / "toolsets.json").write_text(json.dumps({"security": {"tools": TOOLS}}, indent=1), "utf-8")
    (s / "write.json").write_text(json.dumps({"name": "Security repairs", "skills": ["security-repair"], "done": True}, indent=1), "utf-8")
    rows = [{k: r[k] for k in ("key", "model", "job", "cve", "style", "ok", "lesson", "steps", "tokens", "minutes", "tps", "edits", "checked", "note", "grade")} for r in runs]
    by = {}
    for r in rows:
        b = by.setdefault(r["model"], {"runs": 0, "fixed": 0, "lessons": 0, "minutes": 0})
        b["runs"] += 1
        b["fixed"] += r["ok"]
        b["lessons"] += r["lesson"]
        b["minutes"] = round(b["minutes"] + r["minutes"], 1)
    (OUT / "summary.json").write_text(json.dumps({"models": by, "runs": rows}, indent=1, ensure_ascii=False), "utf-8")
    return by


def check(box, only=None):
    bad = []
    for j in jobs():
        if only and j["id"] not in only:
            continue
        beat()
        g = grade(box, j, None, HERE / "work" / "check")
        good = g["fixed"] == 0 and g["kept"] == g["of_keep"]
        say("check", j["id"], j["package"], "good" if good else "BAD", {k: g[k] for k in ("fixed", "of_fix", "kept", "of_keep", "seconds")})
        if not good:
            bad.append(j["id"])
    return bad


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--plan")
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--only", nargs="*")
    a = ap.parse_args()
    box = Box(HERE)
    for d in ("work", "out"):
        (HERE / d).mkdir(exist_ok=True)
    if a.check:
        bad = check(box, a.only)
        say("bad:", bad or "none")
        return 1 if bad else 0
    plan = json.loads(Path(a.plan).read_text("utf-8"))
    end = time.time() + 60 * plan["minutes"]
    bad = set(check(box, a.only))
    js = [j for j in jobs() if j["id"] not in bad and (not a.only or j["id"] in a.only)]
    if not js:
        say("no job works here")
        return 1
    ran = failures = 0
    models = plan["models"]
    for i, m in enumerate(models):
        left = sum(x.get("share", 1) for x in models[i:])
        stop_at = time.time() + (end - time.time()) * m.get("share", 1) / left
        todo = [(j, st) for st in plan.get("styles", ["report", "hint"]) for j in js if not (OUT / "runs" / f"{m['name']}--{j['id']}--{st}.json").exists()]
        if not todo or time.time() > end - 300:
            continue
        srv, crashes = None, 0
        try:
            for j, st in todo:
                if time.time() > stop_at - 120:
                    break
                try:
                    if srv is None:
                        srv = Server(m, OUT / f"server-{m['name']}-{crashes}.log")
                    r = attempt(box, srv, m, j, st, stop_at)
                    ran += 1
                    say(m["name"], j["id"], j["package"], st, "FIXED" if r["ok"] else "not fixed", f"{r['steps']} steps, {r['tokens']} tokens, {r['minutes']} min, {r['tps']} tok/s", r["note"])
                    write_up(plan)
                except RuntimeError as e:
                    say(m["name"], "ERROR:", e)
                    failures += 1
                    crashes += 1
                    if srv:
                        srv.stop()
                        srv = None
                    if crashes >= 2:
                        say(m["name"], "given up after two engine failures")
                        break
        finally:
            if srv:
                srv.stop()
    by = write_up(plan) if (OUT / "runs").exists() else {}
    shutil.rmtree(HERE / "work", ignore_errors=True)
    say("done:", json.dumps(by))
    return 0 if ran else 1


if __name__ == "__main__":
    sys.exit(main())
