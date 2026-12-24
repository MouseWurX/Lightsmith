#!/usr/bin/env python3
"""Turns four outside knowledge bases into Lightwell facts packs. No model reads anything: every fact is copied from
a field of the source, with the words that limit it (species, evidence, "per 100 g") kept in its scope.

    python3 -I knowledge_bases.py <base> <folder of downloads> <library folder>      base: uniprot, mesh, chebi, usda

Each writes <library>/<base>-facts/ (facts.jsonl, pack.json). Lightsmith indexes the pack when it first sees it.
What to download is in sources.txt beside this file. Standard library only; the downloads are only ever read as text.
"""
import csv, gzip, io, json, os, re, sys, zipfile
from collections import Counter, defaultdict
from xml.etree import ElementTree

MAX_VALUE = 900   # characters; longer text stops at the end of a sentence, never inside one


def squash(s):
    return " ".join(s.split())


def sentences(text, most=MAX_VALUE):
    """The text whole, or as many whole sentences as fit; "" when not even the first one does."""
    text = squash(text)
    if len(text) <= most:
        return text
    cut = max((m.end() - 1 for m in re.finditer(r"[a-z0-9)\]]\. (?=[A-Z\[(])", text[:most + 1])), default=0)
    return text[:cut]


def some(items, most):
    """A joined list. When it is too long to give whole, it says how many of how many it shows."""
    items = list(dict.fromkeys(i for i in items if i))
    shown = items[:most]
    while len(shown) > 1 and sum(len(i) + 2 for i in shown) > MAX_VALUE:
        shown.pop()
    return "; ".join(shown) + (f" ({len(shown)} of {len(items)} shown)" if len(shown) < len(items) else "")


def key(s):
    return " ".join(w for w in re.split(r"[\W_]+", s.lower()) if w)


class Pack:
    """Writes facts.jsonl. Values that share a thing, property and scope become one fact, because Lightwell reads two
    rows with the same three as sources that disagree."""

    def __init__(self, lib, pid, name, licence, source):
        self.dir = os.path.join(lib, pid)
        self.meta = dict(id=pid, name=name, kind="reference", licence=licence, source=source, facts=0, built="")
        self.rows, self.order = {}, []

    def add(self, thing, prop, value, path, piece, source, unit="", scope=""):
        thing, prop, value, scope = squash(thing), squash(prop), squash(value), squash(scope)
        if not (key(thing) and key(prop) and value):
            return
        k = (key(thing), prop.lower(), scope.lower())
        if k in self.rows:
            r = self.rows[k]
            # Whole values only: one that would make the fact too long to show is left out.
            if value not in r["value"] and len(r["value"]) + len(value) < MAX_VALUE:
                r["value"] += (" " if r["value"].endswith(".") else "; ") + value
            return
        self.rows[k] = dict(thing=thing, property=prop, value=value, unit=unit, scope=scope, quality=1.0,
                            pack=self.meta["id"], piece=piece, source=source, path=path)

    def write(self):
        if not self.rows:
            sys.exit("no facts found: is this the right download?")
        os.makedirs(self.dir, exist_ok=True)
        part = os.path.join(self.dir, "facts.jsonl.part")
        with open(part, "w", encoding="utf-8", newline="\n") as w:
            for r in self.rows.values():
                w.write(json.dumps(r, ensure_ascii=False) + "\n")
        os.replace(part, os.path.join(self.dir, "facts.jsonl"))
        self.meta["facts"] = len(self.rows)
        with open(os.path.join(self.dir, "pack.json"), "w", encoding="utf-8", newline="\n") as w:
            json.dump(self.meta, w, indent=2, ensure_ascii=False)
        things = len({k[0] for k in self.rows})
        print(f"{self.meta['id']}: {len(self.rows)} facts about {things} things")
        for p, n in Counter(r["property"] for r in self.rows.values()).most_common(30):
            print(f"  {n:7} {p}")


def lines_of(path):
    f = gzip.open(path, "rb") if path.endswith(".gz") else open(path, "rb")
    with io.TextIOWrapper(f, encoding="utf-8", errors="strict") as t:
        yield from (l.rstrip("\r\n") for l in t)


def files(folder, pattern):
    got = sorted(os.path.join(folder, f) for f in os.listdir(folder) if re.fullmatch(pattern, f))
    if not got:
        sys.exit(f"nothing in {folder} matches {pattern}")
    return got


# ---------------------------------------------------------------- UniProt Swiss-Prot (text format)

SPECIES = {"9606": "human", "10090": "mouse", "10116": "rat", "559292": "baker's yeast", "83333": "E. coli K-12",
           "7227": "fruit fly", "6239": "C. elegans", "7955": "zebrafish", "3702": "Arabidopsis"}
SHOWN = ("0000269", "0007744", "0000303", "0000312")           # an experiment, or a paper's own statement
GUESSED = ("0000250", "0000255", "0000256", "0000259", "0000305")  # similarity, prediction, a curator's inference


def join_wrapped(parts):
    """UniProt wraps after hyphens and slashes too: "alpha-" + "helix" is one word, "alpha-" + "and" is two."""
    out = ""
    for p in parts:
        glue = "" if not out or (out[-1] in "-/" and out[-2:-1] != " " and not re.match(r"(and|or|to)\b", p)) else " "
        out += glue + p
    return out


def evidence(raw):
    codes = re.findall(r"ECO:(\d{7})", raw)
    return "inferred, not shown by experiment" if codes and all(c in GUESSED for c in codes) else ""


def plain(raw):
    t = re.sub(r"\s*\{ECO:[^}]*\}", "", raw)
    t = re.sub(r"\s*\((?:Ref\.\d+|PubMed:\d+)(?:,\s*(?:Ref\.\d+|PubMed:\d+))*\)", "", t)
    t = re.sub(r"\s+([.,;])", r"\1", squash(t)).strip()
    return re.sub(r"(?<!\.)\.\.(?=\s|$)", ".", t)   # "transport. {evidence}." leaves two


def swissprot(path):
    """Each entry as {code: [lines]}."""
    e = defaultdict(list)
    for l in lines_of(path):
        if l.startswith("//"):
            yield e
            e = defaultdict(list)
        elif len(l) > 5:
            e[l[:2]].append(l[5:])


def comments(cc):
    out, now = [], None
    for l in cc:
        if l.startswith("-----"):
            break
        if l.startswith("-!- "):
            topic, _, rest = l[4:].partition(":")
            now = (topic.strip(), [rest.strip()] if rest.strip() else [])
            out.append(now)
        elif now:
            now[1].append(l.strip())
    return out


def name_of(de):
    """The recommended name, the other full names and the EC numbers, for the whole protein only (not the parts
    listed after Contains: or Includes:)."""
    rec, alts, ecs = "", [], []
    for l in de:
        if re.match(r"(Contains|Includes):", l):
            break
        for m in re.finditer(r"Full=(.*?)(?:\s*\{ECO:[^}]*\})?;", l):
            if not rec:
                rec = m.group(1)
            else:
                alts.append(m.group(1))
        for m in re.finditer(r"Short=(.*?)(?:\s*\{ECO:[^}]*\})?;", l):
            alts.append(m.group(1))
        ecs += re.findall(r"EC=([\d.\-n]+)", l)
    return rec, alts, ecs


def genes_of(e):
    return [g.strip() for g in re.findall(r"\bName=([^;{]+)", " ".join(e["GN"]))]


def first_gene(e):
    return (genes_of(e) or [""])[0]


CAUSE = [("may be caused by", "gene that may cause it"), ("caused by", "gene that causes it"),
         ("susceptibility", "gene that affects susceptibility to it"), ("modifier", "gene that modifies it")]


def uniprot(folder, lib):
    p = Pack(lib, "uniprot-facts", "Proteins (UniProt Swiss-Prot): facts", "CC BY 4.0", "UniProtKB/Swiss-Prot, the hand-reviewed part of UniProt, https://www.uniprot.org")
    paths = files(folder, r"uniprot.*\.(txt|dat)(\.gz)?")
    names, seen = Counter(), set()
    # A first pass counts names, so two proteins of one species with the same name are told apart by gene.
    for path in paths:
        for e in swissprot(path):
            tax = re.search(r"NCBI_TaxID=(\d+)", " ".join(e["OX"]))
            if tax and tax.group(1) in SPECIES and "Reviewed;" in e["ID"][0]:
                names[(key(name_of(e["DE"])[0]), tax.group(1), first_gene(e).lower(), e["AC"][0].split(";")[0])] = 1
    dup = Counter((n, t) for n, t, _, _ in names)
    twins = Counter((n, t, g) for n, t, g, _ in names)   # same name and same gene: only the entry number differs
    diseases = {}
    for path in paths:
        for e in swissprot(path):
            tax = re.search(r"NCBI_TaxID=(\d+)", " ".join(e["OX"]))
            if not tax or tax.group(1) not in SPECIES or "Reviewed;" not in e["ID"][0]:
                continue
            acc = e["AC"][0].split(";")[0]
            if acc in seen:
                continue
            seen.add(acc)
            sp = SPECIES[tax.group(1)]
            human = sp == "human"
            rec, alts, ecs = name_of(e["DE"])
            # Some proteins are made by several identical genes, each with its own Name=.
            genes, gene = genes_of(e), first_gene(e)
            which = gene if gene and twins[(key(rec), tax.group(1), gene.lower())] == 1 else acc
            if human:
                thing = rec
                if dup[(key(rec), tax.group(1))] > 1:
                    thing = f"{rec} ({which})"
            else:
                same = dup[(key(rec), tax.group(1))] > 1
                thing = f"{rec} ({sp}{', ' + which if same else ''})"
            path_ = f"Biology > Proteins > {sp[0].upper() + sp[1:]}"
            src = f"UniProt {acc}"

            def add(prop, value, scope="", unit="", thing=thing):
                p.add(thing, prop, value, path_, f"uniprot-{acc}", src, unit, "; ".join(x for x in ([sp] if human else []) + [scope] if x))

            add("gene that makes it", some(genes, 20))
            for gene_ in genes:
                # "CAT" or "REST" alone would answer to everyday words, so the gene's name carries the word gene.
                p.add(f"{gene_} gene ({sp})" if not human else f"{gene_} gene", "protein it makes", rec, path_, f"uniprot-{acc}", src, "", sp if human else "")
            if human:
                add("other names", some(alts, 12))
            add("enzyme number (EC)", some(ecs, 8))
            sq = re.search(r"(\d+) AA;\s+(\d+) MW", " ".join(e["SQ"]))
            if sq:
                part = "before processing" if any("Precursor" in l for l in e["DE"]) else ""
                add("length", sq.group(1), part, "amino acids")
                if human:
                    add("mass", sq.group(2), part, "Da")
            blocks = defaultdict(list)
            for topic, parts in comments(e["CC"]):
                raw = join_wrapped(parts)
                ev = evidence(raw)
                if topic in ("FUNCTION", "SUBUNIT", "TISSUE SPECIFICITY", "PATHWAY", "INDUCTION", "ACTIVITY REGULATION", "PTM", "DISEASE", "PHARMACEUTICAL"):
                    part = re.match(r"\[([^\]]+)\]: ", raw)
                    text = plain(raw[part.end():] if part else raw)
                    if topic == "DISEASE":
                        disease(p, diseases, add, text, ev, rec, gene, acc)
                        continue
                    prop = {"FUNCTION": "function (what it does)", "SUBUNIT": "binds to and works with", "TISSUE SPECIFICITY": "where in the body it is made",
                            "PATHWAY": "pathway", "INDUCTION": "what turns it up or down", "ACTIVITY REGULATION": "what regulates its activity",
                            "PTM": "changes after it is made", "PHARMACEUTICAL": "use as a medicine"}[topic]
                    if not human and topic not in ("FUNCTION", "SUBUNIT", "PATHWAY"):
                        continue
                    add(prop, sentences(text), "; ".join(x for x in (part.group(1) if part else "", ev) if x))
                elif topic == "SUBCELLULAR LOCATION":
                    raw = raw.split("Note=")[0]
                    part = re.match(r"\[([^\]]+)\]: ", raw)
                    ev = evidence(raw)
                    add("where in the cell it works", sentences(plain(raw[part.end():] if part else raw)), "; ".join(x for x in (part.group(1) if part else "", ev) if x))
                elif topic == "CATALYTIC ACTIVITY":
                    m = re.search(r"Reaction=(.*?);(?= |$)", raw)
                    if m:
                        blocks[("reaction it speeds up", ev)].append(plain(m.group(1)))
                elif topic == "COFACTOR":
                    for m in re.finditer(r"Name=(.*?);", raw):
                        blocks[("cofactor", ev)].append(plain(m.group(1)))
                elif topic == "INTERACTION" and human:
                    # "P01308; P06213: INSR; NbExp=4; IntAct=..." : the partner's gene, and how many experiments saw it.
                    for m in re.finditer(r"[\w-]+; [\w-]+(?: \[[\w-]+\])?(?:: ([^;]+))?;(?: Xeno;)? NbExp=(\d+);", raw):
                        if m.group(1) and int(m.group(2)) >= 3:
                            blocks[("proteins it was seen to bind, by gene", "3 or more experiments")].append((int(m.group(2)), m.group(1).strip()))
            for (prop, sc), v in blocks.items():
                if v and isinstance(v[0], tuple):
                    v = [g for _, g in sorted(v, key=lambda x: (-x[0], x[1]))]
                add(prop, some(v, 15), sc)
            if human:
                variants(add, e["FT"], diseases, acc)
    for d in diseases.values():
        path_ = "Medicine > Diseases with a known gene"
        for prop, genes in d["genes"].items():
            p.add(d["name"], prop, some(genes, 30), path_, d["piece"], d["source"], "", "human")
        if d["about"]:
            p.add(d["name"], "description", d["about"], path_, d["piece"], d["source"])
    p.write()


def disease(p, diseases, add, text, ev, rec, gene, acc):
    m = re.match(r"(.+?) \(([^()]+)\) \[MIM:(\d+)\]: (.*)$", text)
    if not m:
        # A note with no named disease ("Note=Defects in X may be ...") is kept as its own sentence.
        add("role in disease", sentences(re.sub(r"^Note=", "", text)), ev)
        return
    name, short, mim, rest = m.groups()
    about, _, note = rest.partition("Note=")
    low = note.lower()
    prop = next((v for k, v in CAUSE if k in low), "gene linked to it")
    d = diseases.setdefault(mim, dict(name=name, genes=defaultdict(list), about="", piece=f"uniprot-{acc}", source=f"UniProt {acc}, OMIM {mim}"))
    d["genes"][prop].append(f"{gene or acc} ({rec})")
    d["about"] = d["about"] or sentences(about)
    d.setdefault("short", {})[acc] = short
    how = {"gene that causes it": "diseases caused by changes in its gene", "gene that may cause it": "diseases its gene may cause",
           "gene that affects susceptibility to it": "diseases its gene affects susceptibility to", "gene that modifies it": "diseases its gene modifies"}.get(prop, "diseases linked to it")
    add(how, f"{name} ({short})", ev)


def variants(add, ft, diseases, acc):
    """Changes UniProt ties to a named disease, per disease: "508: missing" or "551: G -> D"."""
    feats, now = [], None
    for l in ft:
        if not l.startswith(" "):
            now = [l.split()[0], l.split()[1] if len(l.split()) > 1 else "", []]
            feats.append(now)
        elif now:
            now[2].append(l.strip())
    by = defaultdict(list)
    short = {d["short"][acc]: d["name"] for d in diseases.values() if acc in d.get("short", {})}
    for kind, pos, q in feats:
        if kind != "VARIANT":
            continue
        m = re.search(r'/note="([^"]*)"', join_wrapped(q))
        m = m and re.match(r"(Missing|[A-Z]+ -> [A-Z]+) \(in ([^;)]+)", m.group(1))
        if not m:
            continue
        for s in re.split(r", | and ", m.group(2)):
            if s.strip() in short:
                by[short[s.strip()]].append(f"{pos.replace('..', '-')}: {m.group(1).lower() if m.group(1) == 'Missing' else m.group(1)}")
    for name, v in by.items():
        add("known mutations", some(v, 25), f"found in {name}; position: change")


# ---------------------------------------------------------------- MeSH (XML descriptors)

MESH_TOP = {"A": "Anatomy", "B": "Organisms", "C": "Diseases", "D": "Chemicals and drugs", "E": "Tests and treatments",
            "F": "Psychiatry and psychology", "G": "Processes in the body"}


def mesh_records(path):
    f = gzip.open(path, "rb") if path.endswith(".gz") else open(path, "rb")
    with f:
        top = None
        for event, el in ElementTree.iterparse(f, events=("start", "end")):
            top = el if top is None else top
            if event == "end" and el.tag == "DescriptorRecord":
                texts = lambda at: [squash(x.text or "") for x in el.findall(at)]
                r = dict(name=texts("DescriptorName/String")[0], ui=texts("DescriptorUI")[0], trees=texts("TreeNumberList/TreeNumber"),
                         acts=texts("PharmacologicalActionList/PharmacologicalAction/DescriptorReferredTo/DescriptorName/String"), about="", same=[], other=defaultdict(list))
                how = {}
                for c in el.findall("ConceptList/Concept/ConceptRelationList/ConceptRelation"):
                    how[squash(c.findtext("Concept2UI") or "")] = c.get("RelationName") or "REL"
                for c in el.findall("ConceptList/Concept"):
                    # "Infarction, Myocardial" is an index form of a name, not a name.
                    terms = [squash(t.findtext("String") or "") for t in c.findall("TermList/Term") if t.get("IsPermutedTermYN") != "Y"]
                    terms = [t for t in terms if ", " not in t and t != r["name"]]
                    if c.get("PreferredConceptYN") == "Y":
                        r["about"], r["same"] = squash(c.findtext("ScopeNote") or ""), terms
                    else:
                        r["other"][how.get(c.findtext("ConceptUI"), "REL")] += terms
                yield r
                top.clear()


def mesh(folder, lib):
    p = Pack(lib, "mesh-facts", "Medical terms (MeSH): facts", "Public domain (U.S. National Library of Medicine)", "Medical Subject Headings, U.S. National Library of Medicine, https://www.nlm.nih.gov/mesh")
    path = files(folder, r"desc20\d\d\.xml(\.gz)?")[-1]
    year = re.search(r"desc(20\d\d)", os.path.basename(path)).group(1)
    recs = list(mesh_records(path))
    tree = {n: r["name"] for r in recs for n in r["trees"]}
    kids = defaultdict(list)
    for n, name in tree.items():
        if "." in n:
            kids[n.rsplit(".", 1)[0]].append(name)
    for r in recs:
        mn = [n for n in r["trees"] if n[0] in MESH_TOP]
        if not mn:
            continue   # geography, publishing, professions and the like: not medicine
        # The tree place: the top branch, then the headings above it, at most five levels.
        up = [".".join(mn[0].split(".")[:i]) for i in range(1, mn[0].count(".") + 1)]
        path_ = " > ".join(["Medicine", MESH_TOP[mn[0][0]]] + [tree[u] for u in up if u in tree][:3])

        def add(prop, value, scope=""):
            p.add(r["name"], prop, value, path_, f"mesh-{r['ui']}", f"MeSH {year}, {r['ui']}", "", scope)

        add("definition (medical)", sentences(r["about"]))
        add("filed under (broader terms)", some([tree.get(n.rsplit(".", 1)[0], "") for n in mn if "." in n], 10))
        add("narrower terms", some([k for n in mn for k in kids[n]], 25))
        add("acts as (pharmacological action)", some(r["acts"], 15))
        add("other names", some(r["same"], 15), "MeSH")
        for how, prop in (("NRW", "narrower names filed with it"), ("BRD", "broader names filed with it"), ("REL", "related names filed with it")):
            add(prop, some(r["other"][how], 15), "not the same thing")
    p.write()


# ---------------------------------------------------------------- ChEBI (OBO)

def obo(path):
    now, kind = None, ""
    for l in lines_of(path):
        if l.startswith("["):
            if now:
                yield kind, now
            now, kind = defaultdict(list), l
        elif now is not None and ": " in l:
            k, v = l.split(": ", 1)
            now[k].append(v)
    if now:
        yield kind, now


def quoted(v):
    m = re.match(r'"((?:[^"\\]|\\.)*)"\s*(.*)$', v)
    return (re.sub(r"\\(.)", r"\1", m.group(1)), m.group(2)) if m else ("", v)


def markup(s):
    return re.sub(r"</?(?:small|sub|sup|i|em|b|ital|smallsup|smallsub|greek|locant|stereo|element|protein|arrow)[^>]*>", "", s, flags=re.I)


def heavy(formula):
    """How many of each atom a formula has, hydrogen aside; None when it has parts that can't be counted (R, n)."""
    n = Counter()
    for part in formula.split("."):
        times = re.match(r"\d*", part).group()
        part = part[len(times):]
        if not re.fullmatch(r"(?:[A-Z][a-z]?\d*)+", part):
            return None
        for a, k in re.findall(r"([A-Z][a-z]?)(\d*)", part):
            if a in ("R", "X"):
                return None
            if a not in ("H", "D", "T"):
                n[a] += int(k or 1) * int(times or 1)
    return n


REL = {"has role": "used or acting as (role)", "has part": "contains", "is conjugate base of": "conjugate base of", "is conjugate acid of": "conjugate acid of",
       "is enantiomer of": "mirror image (enantiomer) of", "is tautomer of": "tautomer of", "has functional parent": "derived from", "has parent hydride": "parent hydride"}


def chebi(folder, lib):
    p = Pack(lib, "chebi-facts", "Chemicals (ChEBI): facts", "CC BY 4.0", "ChEBI, Chemical Entities of Biological Interest (EMBL-EBI), entries checked by hand only, https://www.ebi.ac.uk/chebi")
    path = files(folder, r"chebi.*\.obo(\.gz)?")[-1]
    terms, words = {}, {}
    for kind, t in obo(path):
        if kind == "[Typedef]" and t["name"]:
            words[t["id"][0]] = t["name"][0].replace("_", " ")
        elif kind == "[Term]" and t["is_obsolete"] != ["true"] and t["name"]:
            terms[t["id"][0]] = t
    good = {i for i, t in terms.items() if any(re.sub(r"\W", "", s.upper()).startswith(("3STAR", "3_STAR")) for s in t["subset"])}
    if not good:
        sys.exit("no 3-star entries found: the file's star marking has changed")
    if not set(REL) <= set(words.values()):
        sys.exit(f"relations missing from the file: {sorted(set(REL) - set(words.values()))}")
    name = {i: markup(re.sub(r"\\(.)", r"\1", t["name"][0])) for i, t in terms.items()}
    by_name = Counter(key(name[i]) for i in good)
    odd = []
    for i in good:
        t = terms[i]
        thing = name[i] if by_name[key(name[i])] == 1 else f"{name[i]} ({i})"

        def add(prop, value, unit="", scope=""):
            p.add(thing, prop, value, "Chemistry > Chemicals", i.replace(":", "-").lower(), i, unit, scope)

        if t["def"]:
            add("definition (chemical)", sentences(markup(quoted(t["def"][0])[0])))
        props = {}
        for v in t["property_value"]:
            m = re.match(r'(\S+) (?:"((?:[^"\\]|\\.)*)"|(\S+))', v)
            if m:
                props.setdefault(re.split(r"[/:#]", m.group(1))[-1].lower(), m.group(2) or m.group(3))
        # ChEBI holds a formula and a structure for each; where they contradict each other neither is taken.
        inchi = re.match(r"InChI=1S?/([^/]+)", props.get("inchi_string", ""))
        a, b = heavy(props.get("generalized_empirical_formula", "")), heavy(inchi.group(1)) if inchi else None
        if a is not None and b is not None and a != b:
            odd.append(f"{i} {name[i]}: formula {props['generalized_empirical_formula']}, structure {inchi.group(1)}")
            props = {}
        elif re.search(r"/i[^/]*[DT]", props.get("inchi_string", "")):
            props = {}   # heavy hydrogen: the formula field drops or miscounts it
        for names, prop, unit in ((("formula", "generalized_empirical_formula"), "formula", ""), (("mass",), "average mass", "Da"), (("charge",), "charge", ""), (("smiles", "smiles_string"), "SMILES structure", "")):
            v = next((props[n] for n in names if n in props), "")
            if not v or v == "0" and prop == "charge" or len(v) > 300:
                continue
            add(prop, v, unit)
        add("kind of", some([name.get(x.split(" ")[0], "") for x in t["is_a"]], 8))
        rel = defaultdict(list)
        for v in t["relationship"]:
            r, other = v.split(" ")[:2]
            r = words.get(r, r.replace("_", " "))
            if r in REL and other in name:
                rel[REL[r]].append(name[other])
        for prop, v in rel.items():
            # Uses first; "mouse metabolite" and the like only say where it was found.
            add(prop, some(sorted(v, key=lambda x: "metabolite" in x), 25))
        same = {}
        for v in sorted(t["synonym"], key=lambda v: not quoted(v)[1].startswith("EXACT")):
            what, kind = quoted(v)
            what = markup(what)
            if re.match(r"EXACT|RELATED", kind) and "component of" not in what and len(what) <= 120:
                same.setdefault(what.lower(), what)
        same.pop(name[i].lower(), None)
        add("other names", some(same.values(), 15), scope="ChEBI")
    p.write()
    print(f"  {len(odd)} entries whose formula contradicts their structure: formula, mass, charge and SMILES left out")
    for x in odd[:20]:
        print("   ", x)


# ---------------------------------------------------------------- USDA FoodData Central (CSV zips)

MAIN = [("1008", "energy"), ("1003", "protein"), ("1004", "fat"), ("1258", "saturated fat"), ("1005", "carbohydrate"), ("1079", "fibre"), ("2000", "sugars"), ("1253", "cholesterol"), ("1051", "water"), ("1018", "alcohol"), ("1057", "caffeine")]
MINERALS = [("1093", "sodium"), ("1092", "potassium"), ("1087", "calcium"), ("1089", "iron"), ("1090", "magnesium"), ("1091", "phosphorus"), ("1095", "zinc"), ("1098", "copper"), ("1103", "selenium"), ("1101", "manganese")]
VITAMINS = [("1106", "vitamin A (RAE)"), ("1162", "vitamin C"), ("1114", "vitamin D"), ("1109", "vitamin E"), ("1185", "vitamin K1"), ("1165", "thiamin (B1)"), ("1166", "riboflavin (B2)"), ("1167", "niacin (B3)"), ("1175", "vitamin B6"), ("1177", "folate"), ("1178", "vitamin B12"), ("1180", "choline")]
# Newer foods give energy or sugars under another number.
ELSE = {"1008": ["2047", "2048"], "2000": ["1063"]}
UNIT = {"G": "g", "MG": "mg", "UG": "mcg", "KCAL": "kcal"}
SETS = {"foundation_food": "USDA Foundation Foods", "sr_legacy_food": "USDA SR Legacy, 2018", "survey_fndds_food": "USDA survey foods (FNDDS)"}


def table(z, name):
    full = next((n for n in z.namelist() if n.split("/")[-1] == name), None)
    if full:
        with z.open(full) as f:
            yield from csv.DictReader(io.TextIOWrapper(f, encoding="utf-8-sig", newline=""))


def number(s):
    return f"{float(s):.4g}" if float(s) < 1000 else f"{float(s):.0f}"


def usda(folder, lib):
    p = Pack(lib, "usda-food-facts", "Foods (USDA): facts", "CC0 (U.S. Department of Agriculture)", "USDA FoodData Central, without branded foods, https://fdc.nal.usda.gov")
    for path in files(folder, r"FoodData_Central_.*\.zip"):
        with zipfile.ZipFile(path) as z:
            foods = {r["fdc_id"]: r for r in table(z, "food.csv") if r["data_type"] in SETS}
            nut, nbr = {}, {}
            for r in table(z, "nutrient.csv"):
                nut[r["id"]] = r["unit_name"]
                nbr[r.get("nutrient_nbr", "").removesuffix(".0")] = r["id"]   # 205 and 205.2 are two nutrients
            if not nut:
                sys.exit(f"no nutrient.csv in {path}")
            cats = {r["id"]: r["description"] for r in table(z, "food_category.csv")}
            cats.update({r.get("wweia_food_category", r.get("wweia_food_category_code", "")): r["wweia_food_category_description"] for r in table(z, "wweia_food_category.csv")})
            has = defaultdict(dict)
            for r in table(z, "food_nutrient.csv"):
                if r["fdc_id"] in foods and r["amount"]:
                    i = r["nutrient_id"]
                    has[r["fdc_id"]][i if i in nut else nbr.get(i, i)] = r["amount"]
            units = {r["id"]: r["name"] for r in table(z, "measure_unit.csv")}
            portions = defaultdict(list)
            for r in table(z, "food_portion.csv"):
                if r["fdc_id"] not in foods or not r.get("gram_weight"):
                    continue
                unit = units.get(r.get("measure_unit_id", ""), "")
                what = r.get("portion_description") or " ".join(x for x in (r.get("amount", "").removesuffix(".0"), unit if unit != "undetermined" else "", r.get("modifier", "")) if x)
                if what and not re.search("not specified|guideline amount", what, re.I):
                    portions[r["fdc_id"]].append(f"{what} = {number(r['gram_weight'])} g")
        # The same food twice in one set: the newest entry stands.
        newest = {}
        for i, f in foods.items():
            k = (f["data_type"], key(f["description"]))
            if k not in newest or (f["publication_date"], int(i)) > (foods[newest[k]]["publication_date"], int(newest[k])):
                newest[k] = i
        for i in newest.values():
            f = foods[i]
            cat = cats.get(f.get("food_category_id", ""), "")
            path_ = "Food" + (f" > {cat}" if cat else "")
            for prop, wanted in (("nutrition: energy (calories), protein, fat, carbohydrate, fibre, sugars", MAIN), ("minerals: sodium (salt), potassium, calcium, iron, magnesium, zinc", MINERALS), ("vitamins: A, B, C, D, E, K, folate", VITAMINS)):
                got = []
                for n, label in wanted:
                    n = next((x for x in [n] + ELSE.get(n, []) if x in has[i]), None)
                    # Carbohydrate is worked out by difference and can land just below zero; that is no amount.
                    if n and nut.get(n, "") in UNIT and float(has[i][n]) >= 0:
                        got.append(f"{label} {number(has[i][n])} {UNIT[nut[n]]}")
                p.add(f["description"], prop, ", ".join(got), path_, f"fdc-{i}", f"USDA FoodData Central {i}", "", f"per 100 g; {SETS[f['data_type']]}")
            p.add(f["description"], "weight of a serving", some(portions[i], 10), path_, f"fdc-{i}", f"USDA FoodData Central {i}", "", SETS[f["data_type"]])
    p.write()


BASES = dict(uniprot=uniprot, mesh=mesh, chebi=chebi, usda=usda)

if __name__ == "__main__":
    if len(sys.argv) != 4 or sys.argv[1] not in BASES:
        sys.exit(__doc__)
    csv.field_size_limit(1 << 24)
    BASES[sys.argv[1]](sys.argv[2], sys.argv[3])
