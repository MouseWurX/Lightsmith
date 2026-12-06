// GUPPI owns the speed dials (Dec 6 2026, the owner's spec: "GUPPI (the conductor) sets every speed dial itself: chat
// size up to Qwen 4's native 1M (YaRN up to 4M), chat memory levels, expert cache, reading step, lock in RAM with live
// unlock. A hand-set value must never silently lock GUPPI out, and Turbo must never silently override the user's
// pick.")
//
// Off unless `guppiDials` is true (Settings, "Automatic speed settings"), as everything new, so the command line stays
// the one Bob builds (tests/engine_args.rs) until the owner has tried it on npc. With it on:
//   - Chat size: when nothing asks for a size and none is set by hand, GUPPI picks the largest the brain was made for
//     (stretched with YaRN when Long memory is on) whose chat memory fits a quarter of this computer's room. The
//     memory ladder still shrinks it live when memory runs short.
//   - A size or reading step set by hand pins that one dial. GUPPI keeps tuning the others and says so in a note,
//     instead of switching himself off without a word as before.
//   - Turbo keeps a chat memory type picked for a brain by hand, and says so; Turbo's own type is for brains with none.
//   - GUPPI never picks a lossy chat memory type himself: that stays behind Turbo and its quality gate.
//   - Lock in RAM stays the owner's switch until Lamplight can unlock live (asked for in docs/guppi.md): locking
//     without a way to let go would hold RAM a game needs.
// Every function here is pure; build_args passes in what it read.

use super::extras::{self as x};
use super::gguf;
use super::js::{at, is_true};
use crate::place;
use serde_json::Value;

/// The part of the room the chat memory may take, so the brain's own layers and experts keep the rest.
pub const KV_SHARE: f64 = 0.25;

/// GUPPI's dials are on: the conductor runs and the owner turned "Automatic speed settings" on.
pub fn on(cfg: &Value) -> bool {
    x::conductor_on(cfg) && is_true(&cfg["guppiDials"])
}

/// A chat memory type picked by hand for this brain, if there is one (brainMemType).
pub fn picked_mem_type<'a>(cfg: &'a Value, model: &str) -> Option<&'a str> {
    at(cfg, &["brainMemType", model]).as_str().filter(|t| !t.is_empty())
}

/// Turbo would replace a type picked by hand: with GUPPI's dials on the pick stays (mem_type_of), and this is the note.
pub fn turbo_note(cfg: &Value, model: &str) -> Option<String> {
    if !on(cfg) || !is_true(&cfg["turbo"]) {
        return None;
    }
    let t = picked_mem_type(cfg, model)?;
    Some(format!("Fast mode is on, but you picked the {} KV cache for this model, so that pick stays. Clear it to let Fast mode choose.", mem_label(t)))
}

fn mem_label(t: &str) -> &str {
    match t {
        "sharp" => "16-bit",
        "small" => "4-bit",
        "smallest" => "3-bit",
        "standard" => "8-bit",
        t if t.starts_with("progressive") => "progressive",
        t => t,
    }
}

/// The chat size set by hand for this brain: Settings' per-model size when that switch is on, else the one size for
/// every chat (llamacpp.ctx) when it is in the settings file.
pub fn hand_ctx(cfg: &Value, model: &str, info: Option<&gguf::Info>) -> Option<u64> {
    if is_true(&cfg["brainCtxOn"]) {
        let max = info.and_then(|i| i.ctx_train);
        let stretch = info.and_then(x::stretch_plan).map(|(_, most)| most);
        if let Some(v) = place::picked_ctx(cfg, model, max, stretch) {
            return Some(v);
        }
    }
    at(cfg, &["llamacpp", "ctx"]).as_u64().filter(|v| *v > 0)
}

/// What GUPPI reads to pick a chat size.
#[derive(Debug, Clone, Copy)]
pub struct Room {
    /// This computer's RAM in bytes.
    pub ram: f64,
    /// The graphics card's memory in bytes (0: none).
    pub card: f64,
}

/// GUPPI's chat size: the largest size on the menu, up to what the brain was made for (or stretched to with Long
/// memory on), whose chat memory fits KV_SHARE of the room. None when the brain's shape or length can't be read: then
/// the size stays the one Bob would use.
pub fn chat_size(cfg: &Value, info: Option<&gguf::Info>, kv_args: &[String], room: Room) -> Option<u64> {
    let i = info?;
    let per = i.shape.as_ref().map(|s| s.per_token).filter(|p| *p > 0)?;
    let native = i.ctx_train.filter(|c| *c > 0)?;
    let stretch = x::stretch_on(cfg).then(|| x::stretch_plan(i).map(|(_, most)| most)).flatten();
    let budget = place::room_bytes(room.ram, room.card) * KV_SHARE;
    let menu = place::choices_for(Some(native), stretch);
    let fits = |c: u64| place::kv_bytes(Some(per), c as f64, kv_args, "", 4096.0).is_some_and(|b| b <= budget);
    menu.iter().rev().copied().find(|c| fits(*c)).or_else(|| menu.first().copied())
}

/// The note for a chat size GUPPI picked or kept.
pub fn ctx_note(size: u64, by_hand: bool) -> String {
    if by_hand {
        format!("Context size is set by hand to {}. GUPPI keeps it and tunes the other speed settings.", place::ctx_label(size))
    } else {
        format!("GUPPI set the context size to {}, the largest that fits this computer's memory.", place::ctx_label(size))
    }
}

/// The note for a reading step (batch size) set by hand.
pub fn step_note(step: u64) -> String {
    format!("Batch size is set by hand to {step}. GUPPI keeps it and tunes the other speed settings.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn brain(name: &str, ctx: u64, per: u64) -> gguf::Info {
        gguf::Info { arch: "qwen4exp".into(), name: name.into(), ctx_train: Some(ctx), shape: Some(gguf::Shape { layers: 48, mem_layers: 12, per_token: per }), ..Default::default() }
    }
    const GIB: f64 = 1073741824.0;

    #[test]
    fn the_dials_are_off_until_turned_on_and_need_the_conductor() {
        assert!(!on(&json!({})));
        assert!(on(&json!({ "guppiDials": true })));
        assert!(!on(&json!({ "guppiDials": true, "engineTuning": { "mode": "hand" } })));
    }

    #[test]
    fn the_chat_size_is_the_largest_that_fits_a_quarter_of_the_room() {
        let q8 = x::sv(&["-ctk", "q8_0", "-ctv", "q8_0"]);
        // 12 memory layers of 1 KiB a token: 1M tokens of 8-bit cache is ~13 GB; 32 GB RAM and a 16 GB card leave 42 GB
        // of room, so a quarter (10.5 GB) holds 512K, not 1M.
        let i = brain("Qwen4 35B", 1048576, 12 * 1024);
        let room = Room { ram: 32.0 * GIB, card: 16.0 * GIB };
        assert_eq!(chat_size(&json!({}), Some(&i), &q8, room), Some(524288));
        // A small cache per token reaches the native 1M, and Long memory's YaRN reaches 4M.
        let thin = brain("Qwen4 35B", 1048576, 1024);
        assert_eq!(chat_size(&json!({}), Some(&thin), &q8, room), Some(1048576));
        assert_eq!(chat_size(&json!({ "brainCtxStretch": true }), Some(&thin), &q8, room), Some(4194304));
        // Nothing fits: the smallest on the menu. Shape unknown: no pick.
        let fat = brain("Qwen4 35B", 1048576, 1 << 30);
        assert_eq!(chat_size(&json!({}), Some(&fat), &q8, room), Some(8192));
        let mut blind = thin.clone();
        blind.shape = None;
        assert_eq!(chat_size(&json!({}), Some(&blind), &q8, room), None);
    }

    #[test]
    fn a_size_set_by_hand_is_found_and_turbo_keeps_a_picked_memory_type() {
        let i = brain("Qwen4 35B", 1048576, 1024);
        assert_eq!(hand_ctx(&json!({}), "q", Some(&i)), None);
        assert_eq!(hand_ctx(&json!({ "llamacpp": { "ctx": 16384 } }), "q", Some(&i)), Some(16384));
        assert_eq!(hand_ctx(&json!({ "brainCtxOn": true, "brainCtx": { "q": 524288 }, "llamacpp": { "ctx": 16384 } }), "q", Some(&i)), Some(524288));
        let cfg = json!({ "guppiDials": true, "turbo": true, "brainMemType": { "q": "sharp" } });
        assert!(turbo_note(&cfg, "q").unwrap().contains("16-bit"));
        assert_eq!(turbo_note(&cfg, "other"), None);
        assert_eq!(turbo_note(&json!({ "turbo": true, "brainMemType": { "q": "sharp" } }), "q"), None);
    }
}
