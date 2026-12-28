# Handoff: added models are found and shown by name

Reported from the installed app: "The brain own-hf-256x23b didn't load: I can't find the model files for
own-hf-256x23b (looked in ...\manifests\...)". The id belonged to a model file added by hand, and the file was there.

## Places in the code map

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md), Engine install and pin: `engine/args.rs` `resolve`, `shown_name`.
- `crates/brain/src/agent/live.rs` `brain_label`, `load_line` and the "didn't load" messages.

## Cause

The engine read a model's file from `llamacpp.models` only. An added model is listed in `ownModels`, and only Make
default (or Roles) copies it to `llamacpp.models`. Picked any other way it was looked for in Ollama's folder. The
messages showed the internal id, which can say nothing about the model.

## What changed

- `resolve` looks in `ownModels` after `llamacpp.models` and before Ollama's folder.
- Load lines, swap lines, the "didn't load" messages and the step labels show the name on the list.
- An added model whose file has gone is named, with the place it was. One that is off the list is said to be.

## Where it stands

Tests cover the lookup, the names and both messages. Not yet checked in the app.

## Next step

Nothing planned. Taking a model off the list doesn't clear a session's own pick of it; the message then says to choose another.
