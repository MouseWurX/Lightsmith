"""First thing run inside the box: fill in what CPython for WASI lacks, go to /work, then run what was asked
(-c code, -m module, or a script). Nothing here opens a way out: there is no network to reach."""
import os
import runpy
import socket
import sys

sys.path.append("/box/shims")


def _addr(host, port, family=0, type=0, proto=0, flags=0):
    host = "127.0.0.1" if host in (None, "", "localhost") else str(host)
    if ":" in host:
        return [(socket.AF_INET6, type or 1, proto or 6, "", (host, int(port or 0), 0, 0))]
    if not host.replace(".", "").isdigit():
        raise OSError("there is no network in this box")
    return [(socket.AF_INET, type or 1, proto or 6, "", (host, int(port or 0)))]


for name, value in {"getaddrinfo": _addr, "gethostname": lambda: "box", "AF_INET6": 10, "SO_REUSEADDR": 2, "IPPROTO_IPV6": 41,
                    "gaierror": OSError, "SOMAXCONN": 128, "AI_PASSIVE": 1, "IPV6_V6ONLY": 26, "TCP_NODELAY": 1,
                    "SO_KEEPALIVE": 9, "AF_UNIX": 1, "inet_pton": lambda f, a: __import__("ipaddress").ip_address(a).packed}.items():
    if name in ("getaddrinfo", "gethostname") or not hasattr(socket, name):
        setattr(socket, name, value)
for name, value in {"chmod": lambda *a, **k: None, "umask": lambda m: 0o22, "getuid": lambda: 0, "getpid": lambda: 1}.items():
    if not hasattr(os, name):
        setattr(os, name, value)



def _pool():
    """concurrent.futures.thread is left out of this Python; there are no threads, so work runs at once."""
    import types
    from concurrent.futures import _base

    class ThreadPoolExecutor(_base.Executor):
        def __init__(self, *a, **k):
            pass

        def submit(self, fn, /, *a, **k):
            f = _base.Future()
            try:
                f.set_result(fn(*a, **k))
            except BaseException as e:
                f.set_exception(e)
            return f

    m = types.ModuleType("concurrent.futures.thread")
    m.ThreadPoolExecutor = ThreadPoolExecutor
    m.BrokenThreadPool = type("BrokenThreadPool", (_base.BrokenExecutor,), {})
    sys.modules[m.__name__] = m


try:
    import concurrent.futures.thread  # noqa
except ImportError:
    _pool()

os.chdir("/work")
a = sys.argv[1:]
sys.path[0] = "/work"
if a[0] == "-c":
    sys.argv = ["-c"] + a[2:]
    exec(compile(a[1], "<code>", "exec"), {"__name__": "__main__"})
elif a[0] == "-m":
    sys.argv = a[1:]
    runpy.run_module(a[1], run_name="__main__", alter_sys=True)
else:
    sys.argv = a
    runpy.run_path(a[0], run_name="__main__")
