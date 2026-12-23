"""Runs Python inside a WebAssembly box (wasmtime, CPython for WASI).

The box has no network, no subprocesses, no environment of the computer, and sees only the folders handed to it:
/site (test dependencies) and /box read-only, /work (the package under repair) and /tmp.
Memory and run time are capped. Nothing in it can reach the computer's other files."""
import gc
import os
import tempfile
import threading
import time
from pathlib import Path

import wasmtime as w

HERE = Path(__file__).resolve().parent


class Box:
    def __init__(self, base=HERE):
        self.base = Path(base)
        c = w.Config()
        c.epoch_interruption = True
        self.engine = w.Engine(c)
        ready = self.base / "wasi" / "python.cwasm"
        if not ready.exists():
            tmp = ready.with_suffix(f".{os.getpid()}")
            tmp.write_bytes(w.Module.from_file(self.engine, str(self.base / "wasi" / "python.wasm")).serialize())
            tmp.replace(ready)
        self.module = w.Module.deserialize_file(self.engine, str(ready))
        self.linker = w.Linker(self.engine)
        self.linker.define_wasi()
        self.empty = self.base / "empty"
        self.empty.mkdir(exist_ok=True)

    def run(self, work, args, seconds=60, path="/work", mem=1 << 30, read_only=False):
        """Runs `python <args>` with /work as the current folder. Gives (exit code or "timeout"/"crash", output, seconds)."""
        (self.base / "work").mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(prefix="box-", dir=self.base / "work", ignore_cleanup_errors=True) as t:
            t = Path(t)
            (t / "tmp").mkdir()
            (t / "dev").mkdir()
            (t / "dev" / "null").touch()
            out, err = t / "out", t / "err"
            s = w.Store(self.engine)
            s.set_epoch_deadline(1)
            s.set_limits(memory_size=mem)
            c = w.WasiConfig()
            c.argv = ["python", "/box/start.py"] + list(args)
            c.env = [("PYTHONPATH", path + ":/site"), ("PYTHONDONTWRITEBYTECODE", "1"),
                     ("HOME", "/tmp"), ("TMPDIR", "/tmp"), ("PYTHONHASHSEED", "0"), ("PYTHONUTF8", "1"),
                     ("PYTEST_ADDOPTS", "-p no:cacheprovider -p no:faulthandler -p no:threadexception -p no:unraisableexception --capture=sys -o addopts= -o filterwarnings=")]
            c.preopen_dir(str(self.empty), "/", False)
            c.preopen_dir(str(self.base / "site"), "/site", False)
            c.preopen_dir(str(self.base / "box"), "/box", False)
            c.preopen_dir(str(work), "/work", not read_only)
            c.preopen_dir(str(t / "tmp"), "/tmp")
            c.preopen_dir(str(t / "dev"), "/dev")
            c.stdout_file = str(out)
            c.stderr_file = str(err)
            s.set_wasi(c)
            late = []

            def stop():
                late.append(1)
                self.engine.increment_epoch()
            timer = threading.Timer(seconds, stop)
            t0 = time.time()
            timer.start()
            try:
                self.linker.instantiate(s, self.module).exports(s)["_start"](s)
                code = 0
            except w.ExitTrap as e:
                code = e.code
            except Exception as e:
                code = "timeout" if late else "crash"
                err.open("ab").write(b"\n[the box stopped: " + str(e).splitlines()[0].encode()[:200] + b"]")
            finally:
                timer.cancel()
            took = time.time() - t0
            del s, c
            gc.collect()

            def tail(p, n=200_000):
                with open(p, "rb") as f:
                    f.seek(0, os.SEEK_END)
                    f.seek(max(0, f.tell() - n))
                    return f.read().decode("utf-8", "replace")
            text = (tail(out) if out.exists() else "") + (tail(err) if err.exists() else "")
        if code == "timeout":
            text += f"\n[stopped after {seconds} seconds]"
        return code, text, took
