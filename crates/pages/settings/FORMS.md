# Settings forms (`forms.json`)

A setting that holds more than one value (personality, presets, house style, cleanup rules, linked devices and the
like) opens as a form instead of a single control. Each form is described in `forms.json`, keyed by the setting's
catalog key, and drawn by `lightsmith_ui::form` as a dialog over the settings window. The form edits a copy of the
setting; nothing is sent until Save, and the brain's answer decides what happens next: refused, the form stays open
and says why; kept, it closes and the row says "Saved." (or "Saved. Applies after a restart.").

Where the setting is read and saved is still `routes.json` (ROUTES.md): the form reads the key's `get` route fresh
when it opens and saves with the key's `post` route and `write` body, or with its `action.post` route for forms that
send a request (`post` below).

A setting with no form here still opens as plain JSON. Today those are the rows in Models and Performance, which the
Models page and the performance work replace.

## A form

| Field | Meaning |
|---|---|
| `title`, `intro` | The dialog's heading and one or two sentences under it. |
| `fields` | The fields, in order (below). |
| `defaults` | Values for top-level fields the brain leaves out. Adds a Restore defaults button. |
| `post` | `{ "wrap": "add" }`: Save posts `{ "add": <the form> }` to the key's `action.post` route instead of saving the setting. |
| `new` | What an add form starts from, and returns to after each add. |
| `items` | For add forms: the existing items (the key's read value, a list) shown above the fields, each with Remove. `title` and `detail` name the fields shown; `remove` is `{ "route": "...", "body": {...} }`, where `{field}` is replaced with the item's value (the route defaults to `action.post`). |
| `submit` | The Save button's words ("Link device"). |
| `save` | How the edited value is shaped before sending: `rename` (`{ "from": "to" }`), `keep` (top-level fields to send), `listDiff` (a list the brain changes one entry at a time: `{ "path", "add", "remove", "oneAtATime" }`), `newIds` (list items with no `id` get one made from a field: `{ "path", "from" }`, as `my-<name>`). |

## Fields

Every field has `kind` and, except headings, `path` (dotted, from the setting's value; `""` is the value itself),
`label` and an optional `help` line. `when: "path"` shows the field only while that value is on.

| Kind | Edits | Extra fields |
|---|---|---|
| `heading` | Nothing: a group heading. | |
| `switch` | true or false. | |
| `slider` | A whole number. | `min`, `max`, `left`, `right` (the words at each end), `default`. |
| `text` | One line. | `hint`, `max`, `secret` (masked), `required`. |
| `longtext` | Several lines. | `hint`, `max`, `rows`. |
| `number` | A number, checked as you type. | `min`, `max`, `decimals` (0 by default), `unit`, `hint`. |
| `time` | 24-hour time, `HH:MM`. | |
| `duration` | `{ n, unit }` on one line. | `min`, `max`, `units` (`[[value, label], ...]`). |
| `choice` | One of a list. | `options` (`[[value, label], ...]`), `from` (below), `default`. |
| `lines` | A list of strings, one per line. | `hint`, `rows`. |
| `picks` | A list of chosen values. | `options`, `from`, `ordered` (adds Move up; the order is saved). |
| `tools` | `"usual"`, `"none"` or a list of tool groups. | `from` (the groups). |
| `color` | `"#rrggbb"`, with a colour picker. | `default` (shown while empty). |
| `contrast` | Nothing: shows which colour pairs at `path` read poorly (WCAG 4.5:1 for text, 3:1 for the accent). | |
| `list` | A list of objects, each a collapsible card. | `item` (its fields), `new`, `title`, `noun` ("Add preset"), `max`, `ordered`, `fixed` (a field that marks items you cannot change; they are not sent back), `fixedNote`. |
| `map` | An object of name to value. | `value` (the field for each value), `keysFrom` (fixed names from the brain; otherwise names are added and removed), `rowFrom` (each row's own choices and help, from the brain's entry whose `key` is the row's name), `noun`, `keyHint`. |

`empty` (text, number, time, choice) says what an emptied field becomes: `"remove"` drops the key, any other value
(such as `null`) is stored as is. Without it, an empty number or time is refused.

`from` takes choices from a brain answer: `{ "route": "/api/settings", "path": "kokoroVoices", "value": "id", "label":
"name", "only": "here" }`. `route` defaults to the key's own `get` route; `"self"` is the value being edited. The list
may hold plain values, `[value, label]` pairs or objects; an object of `id: label` works too.

## Checks

`cargo test -p lightsmith-page-settings` checks that every form names a catalog key, uses known kinds, says no "Bob"
in anything you read, and that add forms have an `action.post` route. `lightsmith-shot` draws five of the forms over
their section (`form-*.png`).
