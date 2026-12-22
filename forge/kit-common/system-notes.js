// 1.5.52: some chat templates (Qwen 3.8, for one) refuse a system message anywhere but first:
// raise_exception('System message must be at the beginning'). Bob adds short system notes mid-chat (nudges, "Thinking
// time is up", the session-switch note), so for those brains the notes go in as the user's side instead: the first
// system message stays, later ones become "[Note from Bob's own system] ..." on a user turn, merged with a user turn
// right next to it so roles still alternate.
// Nov 30: Ministral 3's template says it its own way: "Only user, assistant and tool roles are supported, got system"
// (it takes one system message first, then refuses the rest). Its 8B and 14B errored on every held-out job.
export const MID_SYSTEM_REFUSED = /system message must be at the beginning|system message.{0,40}(only|first|beginning)|only user, assistant and tool roles are supported/i;
// Nov 30: Mistral's templates (Ministral 3, Devstral Small 2) also need plain user and assistant turns to alternate,
// with tool calls and their results left out of the count: "After the optional system message, conversation roles must
// alternate user and assistant roles except for tool calls and results." A note folded in right after a tool result
// made user, (tools), user: refused. With { alternate: true } such a note goes at the end of that tool result instead,
// and two plain assistant turns in a row are joined. Only for templates that say so (ALTERNATE_ROLES), so brains that
// were tested with notes as user turns (Qwen 3.8) get exactly what they got before.
export const ALTERNATE_ROLES = /roles must alternate/i;
export function foldSystem(messages, { alternate = false } = {}) {
  const out = [];
  let seenOther = false;
  for (const m of messages || []) {
    if (m.role === 'system' && !seenOther) {
      const first = out[0];
      if (first?.role === 'system') out[0] = { ...first, content: `${first.content || ''}\n\n${m.content || ''}`.trim() };
      else out.push(m);
      continue;
    }
    seenOther = true;
    const msg = m.role === 'system' ? { role: 'user', content: `[Note from Bob's own system] ${m.content || ''}` } : m;
    const prev = out[out.length - 1];
    if (alternate && m.role === 'system' && prev?.role === 'tool' && typeof prev.content === 'string') { out[out.length - 1] = { ...prev, content: `${prev.content}\n\n${msg.content}` }; continue; }
    const talk = (x) => x?.role === 'assistant' && typeof x.content === 'string' && !x.tool_calls?.length;
    if (alternate && talk(prev) && talk(msg)) { out[out.length - 1] = { ...prev, content: `${prev.content}\n\n${msg.content}`.trim() }; continue; }
    const plain = (x) => x?.role === 'user' && typeof x.content === 'string' && !x.images?.length;
    if (plain(prev) && plain(msg)) out[out.length - 1] = { ...prev, content: `${prev.content}\n\n${msg.content}` };
    else out.push(msg);
  }
  return out;
}
