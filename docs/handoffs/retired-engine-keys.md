# Retired engine keys (Lamplight 0316)

Branch `claude/lamplight-0316-keys-*`, draft until Lamplight PR 86 (patch 0316) merges. Asked in the shared handoffs
repo, issue 15.

## Where it stands

- The launcher no longer sets `LLAMA_SPEC_WIDTH=auto` (the only one of the five it ever set, behind the guess dial,
  off by default). `extras::RETIRED_ENGINE_KEYS` lists all five.
- `guessDial` stays in saved tuning (config.rs `clean_tuning`/`saved_tuning`, settings_write.rs `merge_tuning`) so
  old configs load; it has no screen in Lightsmith and now does nothing.
- Test: `brain/tests/mtp_args.rs` `retired_engine_keys_are_never_set` (bob, conductor, hand modes, guess dial on,
  Lab MTP pick; also checks `LLAMA_MOE_LOOKAHEAD_DEPTH` stays unset).

## Next

1. When Lamplight PR 86 merges: mark ready, merge on green.

## Code map locations

- brain/src/MAP.md, engine section: `engine/args.rs` (env for the load), `engine/extras.rs` (retired key list).
- brain/tests/MAP.md: `mtp_args.rs`.
