#!/usr/bin/env python3
"""Turns a checkout of Rattle (Anthropic's proof language) into the lines of a Lightwell pack.

    python3 -I rattle_pack.py <checkout> <out folder>

Writes pieces.jsonl (one piece a line: id, title, topic, text, source, licence), programs.tsv (every complete program and
the pieces that hold it), left-out.txt, and notices/ (the licences the pack has to carry). Reads files only: nothing in
the checkout is run or built. Python 3.9 or later, nothing to install.

A program that fits (WHOLE characters) is one piece: its code, contracts, specs, proofs and build file. A longer one
keeps its code and specs in one piece when those fit, and its other files are pieces of their own. A file is cut only
between top-level items, or between the members of an item too long for one piece, whose first lines are then repeated.
No function, contract, proof, definition, table row or code block is ever cut. Every file is put together again from
its pieces and compared with the original before anything is written."""

import json
import os
import re
import shutil
import sys

REPO = "https://github.com/anthropics/rattle"
WHOLE = 12000  # the longest a piece grows to keep a program, or an item, whole
AIM = 2400  # where a piece of a longer file aims to end

# Left out of the pack, with why. Paths are from the top of the checkout.
SKIP = {
    "rattle/library/std/proofs/System/Linux/Wrappers.antt": "generated: 2.8 MB of near-identical proofs, one for each system call",
}
ROOTS = [
    # folder, topic
    ("rattle/docs", "Rattle > Guide and reference"),
    ("rattle/tests/first_programs", "Rattle > Programs in the Rust dialect"),
    ("rattle/tests/programs", "Rattle > Verified programs"),
    ("rattle/examples", "Rattle > Large examples"),
    ("rattle/third_party/lean-zip", "Rattle > Large examples > zlib"),  # crates that examples/zlib builds on
    ("rattle/third_party/adler2", "Rattle > Large examples > zlib"),
    ("rattle/reference", "Rattle > The reference front end"),
    ("rattle/library", "Rattle > Standard library"),
    ("antt/docs", "AnTT > Documentation"),
    ("antt/lib", "AnTT > Library"),
    ("skills", "Rattle > Notes for writing Rattle and AnTT"),
]
SINGLE = ["README.md", "rattle/README.md", "rattle/RELATED_WORK.md", "antt/README.md"]
CODE = {".rt": "rattle", ".rs": "rust", ".antt": "antt", ".c": "c"}
PROGRAM_ROOTS = ("rattle/tests/first_programs/", "rattle/tests/programs/", "rattle/examples/", "rattle/third_party/", "rattle/library/")


def read(path):
    with open(path, encoding="utf-8", newline="") as f:
        return f.read()


# ------------------------------------------------------------------ cutting code

RAW = re.compile(r'b?c?r(#*)"')
CHAR = re.compile(r"b?'(\\(x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]+\}|.)|[^\\'\n])'")


def depths(text):
    """The bracket depth at the start of each line of Rattle or Rust, or None where the brackets don't pair up."""
    out, depth, i, n = [0], 0, 0, len(text)
    while i < n:
        c = text[i]
        end = i + 1
        if text.startswith("//", i):
            end = text.find("\n", i)
            end = n if end < 0 else end
        elif text.startswith("/*", i):
            level, end = 1, i + 2
            while end < n and level:
                if text.startswith("/*", end):
                    level, end = level + 1, end + 2
                elif text.startswith("*/", end):
                    level, end = level - 1, end + 2
                else:
                    end += 1
        elif c in "rbc" and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")) and RAW.match(text, i):
            m = RAW.match(text, i)
            close = text.find('"' + m.group(1), m.end())
            end = n if close < 0 else close + 1 + len(m.group(1))
        elif c == '"':
            while end < n and text[end] != '"':
                end += 2 if text[end] == "\\" else 1
            end += 1
        elif c == "'" and CHAR.match(text, i):
            end = CHAR.match(text, i).end()
        elif c in "{([":
            depth += 1
        elif c in "})]":
            depth -= 1
        out.extend([depth] * text.count("\n", i, end))
        i = end
    return out if depth == 0 and min(out) >= 0 else None


ANTT_NEW = re.compile(r"^(--|pub\b|abbrev\b|unfoldable\b|data\b|record\b|from\b|mod\b|axiom\b|infix|instance\b|private\b|module\b|syntax\b|mutual\b|native\b|@|#)")
SIGNATURE = re.compile(r"(^|\s):(\s|$)")


def indent(line):
    return len(line) - len(line.lstrip(" "))


def starts(lines, first, last, col, deep, kind):
    """The lines in first..last where a new item begins, at column `col`: after a blank line, and never inside brackets,
    nor at a clause of the definition before it."""
    out = []
    for i in range(first + 1, last):
        line = lines[i]
        if lines[i - 1].strip() or not line.strip() or indent(line) != col:
            continue
        t = line.strip()
        if kind == "antt":
            if not (ANTT_NEW.match(t) or SIGNATURE.search(t)):
                continue
        elif t[0] in "})]" or (deep is not None and deep[i] != col // 4):
            continue
        out.append(i)
    return out


def rows_of(lines, a, b):
    """A long table of data (a line that ends in an open bracket, then rows of numbers or short entries), cut between
    its rows with the lines above them repeated, as a table on a page is. None when it isn't one."""
    top = max((i for i in range(a, b) if lines[i].rstrip().endswith("[") and i + 1 < b), key=lambda i: next(j for j in range(i + 1, b + 1) if j == b or indent(lines[j]) <= indent(lines[i]) and lines[j].strip()) - i, default=None)
    if top is None:
        return None
    col = indent(lines[top + 1])
    rows = [i for i in range(top + 1, b) if indent(lines[i]) == col and re.match(r"[\[(\d\-\"]", lines[i].strip())]
    if len(rows) < (b - a) * 0.6:
        return None
    out, at, head = [], a, "".join(lines[a : top + 1])
    for i in rows[1:]:
        if len("".join(lines[at:i])) > AIM:
            out.append(("" if at == a else head, at, i))
            at = i
    return out + [("" if at == a else head, at, b)]


def statements(lines, a, b):
    """A long run of imports, cut between them. None when there is anything else in it."""
    at = [i for i in range(a, b) if re.match(r"\s*(pub )?(from|use|mod|export)\b", lines[i])]
    if len(at) < 8 or any(SIGNATURE.search(x) or " = " in x for x in lines[a:b]):
        return None
    out, first = [], a
    for i in at[1:]:
        if len("".join(lines[first:i])) > AIM:
            out.append(("", first, i))
            first = i
    return out + [("", first, b)]


def units(lines, first, last, col, deep, kind, warn):
    """lines[first:last] as (lines to repeat above, first, last), each a whole item or whole members of a long one."""
    cuts = [first] + starts(lines, first, last, col, deep, kind) + [last]
    out = []
    for a, b in zip(cuts, cuts[1:]):
        if len("".join(lines[a:b])) <= WHOLE:
            out.append(("", a, b))
            continue
        step = 2 if kind == "antt" else 4
        body = next((i for i in range(a, b) if indent(lines[i]) == col + step and lines[i].strip() and lines[a:i] and (kind == "antt" and re.search(r"\bwhere\s*$", lines[i - 1]) or kind != "antt" and lines[i - 1].rstrip().endswith("{") and (deep is None or deep[i] == col // 4 + 1))), None)
        inner = starts(lines, body, b, col + step, deep, kind) if body else []
        if not inner:
            parts = rows_of(lines, a, b) or statements(lines, a, b)
            if not parts:
                warn(len("".join(lines[a:b])))
            out += parts or [("", a, b)]
            continue
        head = "".join(x for x in lines[a:body] if not x.strip().startswith(("//", "--")))
        for n, (h, c, d) in enumerate(units(lines, body, b, col + step, deep, kind, warn)):
            out.append(("" if n == 0 else head + h, a if n == 0 else c, d))
    return out


def cut_code(text, kind, warn):
    """[(repeated lines, text)] whose texts, put together, are `text`."""
    lines = text.splitlines(keepends=True)
    if len(text) <= AIM or not lines:
        return [("", text)]
    deep = None if kind == "antt" else depths(text)
    out = []
    for head, a, b in units(lines, 0, len(lines), 0, deep, kind, warn):
        t = "".join(lines[a:b])
        if out and out[-1][0] == head and len(out[-1][1]) + len(t) <= AIM:
            out[-1] = (head, out[-1][1] + t)
        else:
            out.append((head, t))
    return out


NAMES = {
    "antt": re.compile(r"^\s*(?:(?:abbrev|unfoldable|pub|private|data|record|axiom|instance)\s+)*([^\s(){}:=]+)[^=\n]*\s:(?:\s|$)", re.M),
    "code": re.compile(r"\b(?:fn|struct|enum|trait|union|macro_rules!|type)\s+(\w+)"),
}


def names(text, kind, most=8):
    seen = []
    for m in NAMES["antt" if kind == "antt" else "code"].finditer(text):
        x = m.group(1)
        if x not in seen and re.search(r"[A-Za-z]", x) and x not in ("from", "where", "mod", "let", "in", "use") and not x.startswith("--"):
            seen.append(x)
    return ", ".join(seen[:most])


def code_words(text, most=8):
    """The syntax a piece of a page is about: what its tables list first, then what it names in passing."""
    rows = re.findall(r"^\| `([^`]+)`", text, re.M)
    seen = []
    for x in rows + re.findall(r"(?<!`)`([^`\n]+)`(?!`)", text):
        w = re.search(r"[A-Za-z][\w-]+", x)
        if w and len(x) <= 30 and w.group(0) not in seen:
            seen.append(w.group(0))
    return f" ({', '.join(seen[:most])})" if seen else ""


# ------------------------------------------------------------------ cutting pages


def blocks(lines):
    """A page's lines as (kind, text): head, code, table or text. A line that leads into code or a table stays with it."""
    out, i = [], 0
    while i < len(lines):
        t = lines[i].strip()
        j = i + 1
        fence = re.match(r"(`{3,}|~{3,})", t)
        if fence:
            while j < len(lines) and not (lines[j].strip().startswith(fence.group(1)) and not lines[j].strip().strip(fence.group(1)[0])):
                j += 1
            j += 1
            kind = "code"
        elif re.match(r"#{1,6} ", t) and indent(lines[i]) < 4:
            kind = "head"
        elif t.startswith("|"):
            while j < len(lines) and lines[j].strip().startswith("|"):
                j += 1
            kind = "table"
        else:
            # To the blank line; a list, or text set in under it, goes on past one.
            while j < len(lines) and not re.match(r"\s*(`{3,}|~{3,}|\||#{1,6} )", lines[j]):
                if not lines[j - 1].strip() and lines[j].strip() and indent(lines[j]) == 0 and not re.match(r"[-*] |\d+\. ", lines[j]):
                    break
                if re.match(r"[-*] |\d+\. ", lines[j]) and len("".join(lines[i:j])) > AIM:
                    break
                j += 1
            kind = "text"
        while j < len(lines) and not lines[j].strip():
            j += 1
        if kind == "text" and len("".join(lines[i:j])) > 2 * AIM:
            # A page of one sentence a line and no blank ones: end where a line that starts a sentence follows a full one.
            size = 0
            for k in range(i + 1, j):
                size += len(lines[k - 1])
                if size > AIM and lines[k].strip() and indent(lines[k]) == 0 and re.search(r"[.:|)][*`]*$", lines[k - 1].rstrip() or "."):
                    j = k
                    break
        text = "".join(lines[i:j])
        # Code set in under a list's item, or announced by the line before, isn't parted from it.
        joins = out and out[-1][0] == "text" and kind in ("code", "table") and (indent(lines[i]) > 0 or out[-1][1].rstrip().endswith((":", ".")))
        if joins and len(out[-1][1]) + len(text) <= WHOLE:
            last = out.pop()[1]
            out.append((kind + "+", last + text))
        else:
            out.append((kind, text))
        i = j
    return out


def cut_page(text, warn):
    """[(heading path, repeated lines, text)] whose texts, put together, are `text`."""
    out, path = [], []
    for kind, t in blocks(text.splitlines(keepends=True)):
        if kind == "head":
            level = len(t) - len(t.lstrip("#"))
            path = [p for p in path if p[0] < level] + [(level, re.sub(r"[`*]|\]\([^)]*\)|\[", "", t.strip("# \n")))]
            out.append((" > ".join(p[1] for p in path[-2:]), "", t))
            continue
        here = " > ".join(p[1] for p in path[-2:])
        rows = t.splitlines(keepends=True)
        if len(t) > WHOLE and kind == "table":
            head, part, first = "".join(rows[:2]), "", True
            for r in rows:
                if part and len(part) + len(r) > AIM:
                    out.append((here, "" if first else head, part))
                    part, first = "", False
                part += r
            out.append((here, "" if first else head, part))
            continue
        if len(t) > WHOLE:
            warn(len(t))
        if out and out[-1][0] == here and not out[-1][1] and (len(out[-1][2]) + len(t) <= AIM or len(out[-1][2].splitlines()) <= 2 and out[-1][2].startswith("#")):
            out[-1] = (here, "", out[-1][2] + t)
        else:
            out.append((here, "", t))
    # A short section joins the next one beneath the same heading, so no piece is a lone title.
    joined = []
    for h, r, t in out:
        if joined and not r and not joined[-1][1] and len(joined[-1][2]) < 300 and len(joined[-1][2]) + len(t) <= WHOLE:
            joined[-1] = (h or joined[-1][0], "", joined[-1][2] + t)
        else:
            joined.append((h, r, t))
    return joined


# ------------------------------------------------------------------ programs


def rows_about(readme):
    """What the programs' README says of each folder: {"cat/vectored": "What it shows: ...", ...}."""
    out = {}
    for m in re.finditer(r"^\| (`[^|]*`) \| (.*) \| (.*) \| (.*) \|$", readme, re.M):
        shows, ends, never = (x.strip() for x in m.groups()[1:])
        says = f"What it shows: {shows.rstrip('.')}." + (f" Exits with: {ends}." if ends else "") + (f" Must not prove: {never}" if never else "")
        for name in re.findall(r"`([^`]+)`", m.group(1)):
            out[name] = says
    return out


def deps_of(build, here):
    """The crates of this repository's programs that a build file names, as folders."""
    out = []
    for x in re.findall(r'"(//[^"]+)"', build):
        folder = "rattle/" + x[2:].split(":")[0]
        if folder != here and folder.startswith(PROGRAM_ROOTS[:4]):
            out.append(folder)
    return out


def outside(build):
    """What a build file needs that the pack leaves out: the compiler, the logic, and helpers of other tests."""
    found = {x[2:].split(":")[0] for x in re.findall(r'"(//[^"]+)"', build)}
    return {x for x in found if re.match(r"(compiler|logic|tests/(?!programs|first_programs))", x)}


class Pack:
    def __init__(self, top, commit):
        self.top, self.commit = top, commit
        self.files, self.left, self.long = {}, [], []
        self.pieces, self.programs, self.done = [], [], {}
        self.used = set()

    # -------------------------------------------------------------- reading

    def add_file(self, path):
        full = os.path.join(self.top, path)
        if path in SKIP:
            return self.left.append((path, SKIP[path]))
        real = os.path.relpath(os.path.realpath(full), os.path.realpath(self.top))
        if real.startswith("..") or not os.path.isfile(full):
            return self.left.append((path, "a link that leads nowhere in the checkout"))
        name, ext = os.path.basename(path), os.path.splitext(path)[1]
        if re.match(r"(LICENSE|LICENCE|NOTICE|COPYING|COPYRIGHT|UNLICENSE)", name):
            return None  # kept under notices/
        if ext == ".c" and not path.startswith("rattle/tests/programs/"):
            return self.left.append((path, "C code of a benchmark"))
        if ext not in (*CODE, ".md", ".bazel", ".stderr") and name not in ("output", "expected.txt"):
            return self.left.append((path, "not a page or code: data, a picture or a script"))
        text = read(full)
        if text.strip():
            self.files[path] = text
            m = re.search(r"(?:^|/)third_party/([^/]+)/", real)
            if m:
                self.used.add(real[: m.end(1)])

    def gather(self):
        for path in SINGLE:
            self.add_file(path)
        for root, _ in ROOTS:
            for d, dirs, names_ in os.walk(os.path.join(self.top, root)):
                here = os.path.relpath(d, self.top)
                if here == "rattle/library":
                    dirs.remove("third_party")  # its files are linked from the crates, where they are read
                dirs.sort()
                for n in sorted(names_):
                    self.add_file(os.path.join(here, n))

    # -------------------------------------------------------------- writing

    def licence(self, paths):
        extra = set()
        for p in paths:
            real = os.path.relpath(os.path.realpath(os.path.join(self.top, p)), os.path.realpath(self.top))
            m = re.search(r"(?:^|/)third_party/([^/]+)/", real)
            if m:
                extra.add(m.group(1))
        return "Apache-2.0, Copyright 2026 Anthropic PBC" + (f"; parts follow {', '.join(sorted(extra))}, under the licences in the pack's notices folder" if extra else "")

    def piece(self, title, topic, text, paths):
        n = len(self.pieces)
        source = f"{REPO}/blob/{self.commit}/{paths[0]}"
        self.pieces.append({"id": f"rattle-{n:05}", "title": title, "topic": topic, "text": text.strip("\n"), "source": source, "licence": self.licence(paths)})
        return f"rattle-{n:05}"

    def topic(self, path):
        for root, topic in ROOTS:
            if path.startswith(root + "/"):
                parts = path[len(root) + 1 :].split("/")[:-1]
                return " > ".join([topic, *parts[:2]])
        return "Rattle > Guide and reference"

    def fenced(self, path, text):
        lang = CODE.get(os.path.splitext(path)[1], "")
        ticks = "`" * max(3, 1 + max((len(x) for x in re.findall(r"`+", text)), default=0))
        return f"File {path}:\n{ticks}{lang}\n{text.rstrip(chr(10))}\n{ticks}\n"

    def verdict(self, path, text):
        """For the reference's test cases: what each says it must give, in words."""
        wants = re.findall(r"^//= (.*)$", text, re.M)
        if not wants or not path.startswith("rattle/reference/tests/"):
            return ""
        w = "; ".join(wants)
        if "/programs/" in path:
            return f"A complete small program. When run it gives: {w}.\n"
        if w.startswith("valid"):
            return "Correct Rattle: the front end accepts it.\n"
        return f"WRONG ON PURPOSE, don't copy: the front end must not accept this. Its verdict: {w}.\n"

    def split_file(self, path):
        """Pieces for one file that no whole-program piece holds."""
        text, ext = self.files[path], os.path.splitext(path)[1]
        warn = lambda n: self.long.append((n, path))
        ids = []
        if ext == ".md":
            title = re.search(r"^# (.+)$", text, re.M)
            name = re.sub(r"[`*]", "", title.group(1)) if title else os.path.basename(path)
            parts = cut_page(text, warn)
            assert "".join(t for _, _, t in parts) == text, path
            for h, again, t in parts:
                h = h.removeprefix(name).removeprefix(" > ")
                title = f"{name}: {h}" if h else name
                if path.startswith(("rattle/docs/", "skills/")):
                    # The guide's titles name the syntax they explain, so "never_panics" finds the page that says what it means.
                    title += code_words(t)
                ids.append(self.piece(title, self.topic(path), again + t, [path]))
        elif ext in CODE:
            kind = "antt" if ext == ".antt" else "code"
            parts = cut_code(text, kind, warn)
            assert "".join(t for _, t in parts) == text, path
            short = re.sub(r"^(rattle/)?(tests/)?", "", path)
            # A title counts twice in search. The names a proof defines are left out of it: they repeat those of the
            # function it proves, and twelve thousand proofs would stand before the code and the guide.
            proof = kind == "antt" and re.search(r"/proofs/|/[Ll]emmas/|/logic/", path)
            role, about = "", ""
            if path.startswith("rattle/library/") and "/tests/" not in path:
                crate = path.split("/")[2]
                if kind != "antt":
                    role, about = f"Rattle standard library, {crate}: ", f"Source and contracts from Rattle's `{crate}` library.\n"
                elif not proof:
                    role, about = f"Rattle standard library specs, {crate}: ", f"Definitions that the contracts of Rattle's `{crate}` library use.\n"
            if proof:
                role = "Proofs in "
                if path.startswith("rattle/tests/programs/"):
                    short = os.path.basename(path)  # the program's own name is left to the piece that holds the program
            elif "/reference/tests/programs/" in path:
                role, short = "Rattle test program ", short.removeprefix("reference/tests/programs/").removesuffix(".rt")
            for n, (again, t) in enumerate(parts):
                what = "" if proof else names(t, kind)
                of = f" (part {n + 1} of {len(parts)})" if len(parts) > 1 else ""
                ids.append(self.piece(f"{role}{short}{of}" + (f": {what}" if what else ""), self.topic(path), self.verdict(path, text) + about + self.fenced(path, again + t), [path]))
        self.done[path] = ids
        return ids

    # -------------------------------------------------------------- programs

    def crates(self):
        """{folder: its files}, for each folder of a build file with code under src/."""
        folders = {os.path.dirname(p) for p in self.files if p.endswith("/BUILD.bazel") and p.startswith(PROGRAM_ROOTS)}
        folders |= {p[: p.index("/src/")] for p in self.files if p.startswith(PROGRAM_ROOTS) and "/src/" in p}
        out = {}
        for p in self.files:
            if p.startswith(PROGRAM_ROOTS) and not p.endswith(".md"):
                d = os.path.dirname(p)
                while d and d not in folders:
                    d = os.path.dirname(d)
                if d:
                    out.setdefault(d, []).append(p)
        return {d: fs for d, fs in out.items() if any(f.startswith(d + "/src/") for f in fs)}

    def build_programs(self):
        crates = self.crates()
        about = rows_about(self.files["rattle/tests/programs/README.md"])
        order = {"BUILD.bazel": 0, "src": 1, "specs": 2, "lemmas": 3, "proofs": 4}
        key = lambda d: lambda p: (order.get(p[len(d) + 1 :].split("/")[0], 5), not p.endswith(("main.rt", "lib.rt", "Lib.antt")), p)
        for folder in sorted(crates):
            main = f"{folder}/src/main.rt"
            if main not in self.files:
                continue
            # Its own crate first, then the crates of the same program that it builds on.
            chain, todo = [], [folder]
            while todo:
                d = todo.pop(0)
                if d in chain or d not in crates:
                    continue
                chain.append(d)
                todo += deps_of(self.files.get(f"{d}/BUILD.bazel", ""), d)
            files = [p for d in chain for p in sorted(crates[d], key=key(d))]
            needs = sorted(set().union(*(outside(self.files.get(f"{d}/BUILD.bazel", "")) for d in chain)))
            short = re.sub(r"^rattle/(tests/)?", "", folder)
            name = short.split("/", 1)[1] if short.startswith(("programs/", "first_programs/")) else short
            says = about.get(name) or about.get(name.removesuffix("/app")) or ""
            unproved = "proved = False" in self.files.get(f"{folder}/BUILD.bazel", "")
            refused = any(p.endswith(".stderr") for p in files)
            tested = "/library/" in folder or "/tests" in folder.removeprefix("rattle/tests")
            kind = "Rattle test program" if tested else "Rattle program"
            whole = f"{kind} {short}, complete." if not needs else f"{kind} {short}. Not complete here: it also builds on {', '.join(needs)}, which this pack leaves out."
            intro = whole if not refused else f"{kind} {short}. Some of its files are WRONG ON PURPOSE: the .stderr files hold the errors the compiler must give for them."
            if short.startswith("first_programs/"):
                intro += " Written in the Rust dialect (#![dialect(Rust)]): proved safe with no contracts and no proof by hand."
            if unproved:
                intro += " Built with proved = False, so nothing about it is proved."
            if says:
                intro += "\n" + says
            text = lambda some: "\n".join(self.fenced(p, self.files[p]) for p in some)
            proofs = [p for p in files if "/proofs/" in p or "/lemmas/" in p]
            code = [p for p in files if p not in proofs]
            what = names("\n".join(self.files[p] for p in code if p.endswith(".rt")), "code", 6)
            # Its name twice, so that asking for it by name finds it before the proofs and parts that also carry the name.
            title = f"{kind} {name}: the whole program {name}" + (f" ({what})" if what else "")
            size = lambda some: len(intro) + len(text(some))
            if size(files) <= WHOLE:
                how, held = "whole", files
                body = f"{intro}\n\n{text(files)}"
            elif size(code) <= WHOLE:
                how, held = "code whole, proofs apart", code
                body = f"{intro} Its code, contracts and specs are here; its proofs are pieces of their own: {', '.join(proofs)}\n\n{text(code)}"
            else:
                how, held = "file by file", []
                title = title.replace("the whole program", "the files of")
                body = f"{intro} It is too long for one piece. Look up these files by name:\n" + "".join(f"- {p} ({len(self.files[p]):,} characters)\n" for p in files)
            pid = self.piece(title, self.topic(main), body, [main, *[f for f in files if f != main]])
            for p in held:
                self.done.setdefault(p, [pid])
            self.programs.append({"program": folder, "how": how, "complete": "no" if needs else "yes", "piece": pid, "files": len(files), "characters": sum(len(self.files[p]) for p in files), "proved": "no" if unproved else "some files refused" if refused else "yes", "kind": "test" if tested else "program", "all": files})

    def build(self):
        self.gather()
        self.build_programs()
        for path in self.files:
            if path in self.done:
                continue
            if os.path.splitext(path)[1] in (*CODE, ".md"):
                self.split_file(path)
            elif path.endswith(".bazel"):
                self.left.append((path, "a library's build file"))
            else:
                self.left.append((path, "a test's expected output"))
        for path, text in self.files.items():
            m = re.search(r"^fn main", text, re.M)
            if m and path.startswith("rattle/reference/tests/programs/"):
                self.programs.append({"program": path, "how": "whole" if len(self.done[path]) == 1 else "file by file", "complete": "yes", "piece": self.done[path][0], "files": 1, "characters": len(text), "proved": "no", "kind": "test", "all": [path]})

    def notices(self, out):
        """Every licence and notice for what the pack holds, in the folders the checkout keeps them in."""
        keep = [p for p in ("LICENSE", "NOTICE", "rattle/LICENSE", "rattle/NOTICE", "antt/LICENSE", "antt/NOTICE.md")]
        # NOTICE says some files follow a project without lying in its folder, so every project's licence goes along.
        for folder in ("rattle/third_party", "rattle/library/third_party", "antt/third_party", *sorted(self.used)):
            for d, _, fs in os.walk(os.path.join(self.top, folder)):
                keep += [os.path.relpath(os.path.join(d, f), self.top) for f in fs if re.match(r"(LICENSE|LICENCE|NOTICE|COPYING|COPYRIGHT|UNLICENSE|AUTHORS)", f) and os.path.splitext(f)[1] not in CODE]
        for p in sorted(set(keep)):
            to = os.path.join(out, "notices", p)
            os.makedirs(os.path.dirname(to), exist_ok=True)
            shutil.copyfile(os.path.join(self.top, p), to)
        return len(set(keep))


def main():
    top, out = sys.argv[1], sys.argv[2]
    head = read(os.path.join(top, ".git/HEAD")).strip()
    if not re.fullmatch(r"[0-9a-f]{40}", head):
        sys.exit("check out the commit itself (git checkout <commit>), so the pack can name it")
    p = Pack(top, head)
    p.build()
    os.makedirs(out, exist_ok=True)
    with open(os.path.join(out, "pieces.jsonl"), "w", encoding="utf-8") as f:
        for x in p.pieces:
            f.write(json.dumps(x, ensure_ascii=False) + "\n")
    with open(os.path.join(out, "programs.tsv"), "w", encoding="utf-8") as f:
        f.write("program\tkind\thow it is held\tcomplete\tproved\tfiles\tcharacters\tfirst piece\tall pieces\n")
        for x in p.programs:
            ids = list(dict.fromkeys([x["piece"]] + [i for q in x["all"] for i in p.done.get(q, [])]))
            f.write("\t".join(map(str, (x["program"], x["kind"], x["how"], x["complete"], x["proved"], x["files"], x["characters"], x["piece"], " ".join(ids)))) + "\n")
    with open(os.path.join(out, "left-out.txt"), "w", encoding="utf-8") as f:
        f.writelines(f"{a}\t{b}\n" for a, b in sorted(p.left))
    kept = p.notices(out)
    lost = [q for q in p.files if not p.done.get(q) and os.path.splitext(q)[1] in (*CODE, ".md")]
    print(json.dumps({"commit": head, "files read": len(p.files), "pieces": len(p.pieces), "programs": len(p.programs), "files lost": lost, "left out": len(p.left), "notices": kept, "items longer than a piece": sorted(p.long, reverse=True)[:40]}, indent=1))


if __name__ == "__main__":
    main()
