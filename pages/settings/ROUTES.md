# Settings route map (`routes.json`)

Lightsmith's settings page reads and saves every setting in `ui/settings-catalog.json` through the brain's API.
`routes.json` says where each one lives. A key with no entry uses the default: its value is at the key's dotted path in
`GET /api/settings`, and it is saved with `POST /api/settings` and a body nested from the dotted key
(`a.b` saves `{"a": {"b": value}}`).

```json
{
  "version": 1,
  "default": { "get": "/api/settings", "post": "/api/settings" },
  "prefixes": [ { "prefix": "moreTools.", "get": "/api/more-tools", "read": "{rest}", "post": "/api/more-tools", "write": { "{rest}": "$v" } } ],
  "keys": { "someKey": { "get": "...", "read": "a.b", "post": "...", "write": { "x": "$v" } } }
}
```

Lookup order: `keys`, then the first matching `prefixes` entry, then `default`.

| Field | Meaning |
|---|---|
| `get` | GET route that returns the value. |
| `read` | Dotted path to the value in that answer. `{rest}` is the key after the prefix, `{key}` the whole key. Default: the key itself (or `{rest}` for a prefix). Digits index arrays. A key that itself contains dots (`llamacpp.port` in a flat object) is matched whole. |
| `post` | Route that saves it. `method` overrides POST. |
| `write` | Body template. A string that is exactly `"$v"` becomes the value; `{rest}` and `{key}` are replaced in object keys and strings. Default: nested from the key. |
| `map` | `[[lightsmithValue, brainValue], ...]` when the two differ (a select over a boolean, renamed options). |
| `options` | Where a select's options come from at run time: `{ "get": route, "path": "a.b", "value": "id", "label": "name" }` (`value`/`label` are fields of each item; leave them out for a list of plain strings). |
| `absent` | The value to use when the answer leaves the key out (some keys are only listed once saved, or while on). |
| `whole` | `{ "from": "a", "at": "patch.a" }`: the route rebuilds the whole object, so the body at `at` is merged onto the current object at `from` of the GET answer before sending. |
| `writeOnly` | Secrets the brain never sends back: `{ "get": route, "saved": "a.b" }` names a boolean that is true once one is saved. |
| `local` | `true`: kept by Lightsmith itself in prefs.json (Bob kept it in the browser), shared with the window, which acts on its own switches (alerts, read aloud, wake word, launch at startup). |
| `action` | For `action` rows: `{ "post": route, "body": {...} }`, or `{ "goTo": "lab" }` to open a page, or `{ "open": "a.b" }` to open the path at `a.b` of `GET /api/settings`. |
| `restart` | `true`: the brain applies it at its next start; the page says so after saving. |
| `skip` | Why the round-trip check cannot run here (for example, it changes the computer's login items). The row still works. |
| `note` | Anything a reader needs. |

`tools/roundtrip.py` checks every key against a running Node brain: read, write a different value, read back, put the
original back.
