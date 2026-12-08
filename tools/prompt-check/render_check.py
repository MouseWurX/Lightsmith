#!/usr/bin/env python3
"""Renders saved chat requests through a chat template and reports, for each request, how much of the rendered
prompt is the same as the request before it (the part the engine can reuse from its cache) and how much it has to
read again. A request that only adds to the last one reuses everything up to the old generation prompt.

    python3 -I render_check.py TEMPLATE.jinja REQUESTS.json [--steady-top]

REQUESTS.json is a list of /v1/chat/completions bodies, as brain/tests/live.rs writes them with STEADY_SAVE set.
Arguments of tool calls are turned into objects first, as llama-server does before rendering. Needs jinja2.
"""
import json
import sys

import jinja2


def render(template, body):
    def raise_exception(msg):
        raise jinja2.TemplateError(msg)

    env = jinja2.Environment(trim_blocks=True, lstrip_blocks=True, extensions=["jinja2.ext.loopcontrols"])
    env.globals["raise_exception"] = raise_exception
    env.filters["items"] = lambda d: list(d.items())
    src = template.replace("{%- generation -%}", "").replace("{%- endgeneration -%}", "")
    msgs = []
    for m in body["messages"]:
        m = dict(m)
        if m.get("tool_calls"):
            calls = []
            for c in m["tool_calls"]:
                c = json.loads(json.dumps(c))
                a = c.get("function", {}).get("arguments")
                if isinstance(a, str):
                    c["function"]["arguments"] = json.loads(a) if a.strip() else {}
                calls.append(c)
            m["tool_calls"] = calls
        msgs.append(m)
    kw = dict(body.get("chat_template_kwargs") or {})
    if "reasoning_effort" in body and "reasoning_effort" not in kw:
        kw["reasoning_effort"] = body["reasoning_effort"]
    return env.from_string(src).render(messages=msgs, tools=body.get("tools") or None, add_generation_prompt=True, **kw)


def main():
    template = open(sys.argv[1], encoding="utf-8").read()
    bodies = json.load(open(sys.argv[2], encoding="utf-8"))
    prev = None
    again_total = all_total = 0
    for i, b in enumerate(bodies):
        text = render(template, b)
        if prev is None:
            print(f"request {i}: {len(text)} characters, all new")
        else:
            same = 0
            for x, y in zip(prev, text):
                if x != y:
                    break
                same += 1
            again = len(text) - same
            again_total += again
            all_total += len(text)
            whole = " (only adds)" if same == len(prev) else f" (differs at character {same} of the last {len(prev)})"
            print(f"request {i}: {len(text)} characters, {again} read again{whole}")
        prev = text
    print(f"total after the first request: {again_total} of {all_total} characters read again")


if __name__ == "__main__":
    main()
