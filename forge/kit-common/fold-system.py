# Shared harness fix (kit-common, Nov 30). do-jobs.mjs at HARNESS_SHA ced02c1c + Bob PR #409's system-notes.js:
#  - { alternate } for Mistral-style templates ("roles must alternate"), as the families kit had it inline;
#  - --fold-system on: fold Bob's mid-chat system notes from the first request. vLLM has no /props, so do-jobs can't read
#    the template there; Qwen 3.8's template refuses a system message after the first (cost loop-her 14 of 22 failures).
#    Bob itself folds for that template (1.5.52), so folding is what the brain gets in Bob;
#  - each run records look_closer and fold_system (run facts only: never training text).
# Each edit is applied once and skipped if already there, so it also runs on a tree an older kit patched.
import sys
p = sys.argv[1]; s = open(p).read()
STRICT_OLD = "let strict = null;\nconst strictTemplate = async () => {\n  if (strict === null) { try { strict = MID_SYSTEM_REFUSED.test(String((await (await fetch(`${url}/props`, { headers: auth })).json())?.chat_template || '')); } catch { strict = false; } }"
STRICT_FAM = "let strict = null, alternate = false;\nconst strictTemplate = async () => {\n  if (strict === null) { try { const t = String((await (await fetch(`${url}/props`, { headers: auth })).json())?.chat_template || ''); strict = MID_SYSTEM_REFUSED.test(t); alternate = ALTERNATE_ROLES.test(t); } catch { strict = false; } }"
STRICT_NEW = "let strict = String(o['fold-system'] ?? 'off').toLowerCase() === 'on' ? true : null, alternate = false; // --fold-system on: fold from the first request\nconst strictTemplate = async () => {\n  if (strict === null) { try { const t = String((await (await fetch(`${url}/props`, { headers: auth })).json())?.chat_template || ''); strict = MID_SYSTEM_REFUSED.test(t); alternate = ALTERNATE_ROLES.test(t); } catch { strict = false; } }"
edits = [
 (["const { MID_SYSTEM_REFUSED, foldSystem } = await import(bobUrl('system-notes.js'));"],
  "const { MID_SYSTEM_REFUSED, ALTERNATE_ROLES, foldSystem } = await import(bobUrl('system-notes.js'));"),
 ([STRICT_OLD, STRICT_FAM], STRICT_NEW),
 (["const msgs = (await strictTemplate()) ? foldSystem(out) : out;"], "const msgs = (await strictTemplate()) ? foldSystem(out, { alternate }) : out;"),
 (["if (!strict && MID_SYSTEM_REFUSED.test(full)) { strict = true; asks--; return this.chat(q); }"],
  "if (!alternate && ALTERNATE_ROLES.test(full)) { strict = true; alternate = true; asks--; return this.chat(q); }\n        if (!strict && MID_SYSTEM_REFUSED.test(full)) { strict = true; asks--; return this.chat(q); }"),
 (["    effort, solo_effort: solo,"], "    effort, solo_effort: solo, look_closer: Boolean(kit.cfg.lookCloser), fold_system: Boolean(strict),"),
]
done = []
for olds, new in edits:
    if s.count(new) == 1: continue
    o = [x for x in olds if s.count(x) == 1 and (x != olds[0] or new not in s)]
    if not o: sys.exit(f"fold-system: can't place: {new[:70]}")
    s = s.replace(o[0], new); done.append(new[:40])
open(p, 'w').write(s); print(f'fold-system: {len(done)} edits made, {len(edits) - len(done)} already there')
