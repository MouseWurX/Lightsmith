// Writes the brain files of the parity homes place, place-turbo and place-ollama (tests/homes/<home>/home/...): GGUF
// headers shaped like real brains (dense and made of experts, hybrid ones that keep a chat memory in only some layers,
// several quant sizes), with no weights. Each is saved as "<name>.sparse-<bytes>", which the parity test copies as
// <name> stretched to the real file's size without writing it, so room and size checks see a real brain.
//   node crates/brain/tools/place-fixtures.mjs
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const homes = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'tests', 'homes');

const T = { U32: 4, I32: 5, F32: 6, BOOL: 7, STRING: 8, ARRAY: 9, U64: 10 };
function gguf(kv, tensors = []) {
  const parts = [];
  const u32 = (n) => { const b = Buffer.alloc(4); b.writeUInt32LE(n); parts.push(b); };
  const i32 = (n) => { const b = Buffer.alloc(4); b.writeInt32LE(n); parts.push(b); };
  const f32 = (n) => { const b = Buffer.alloc(4); b.writeFloatLE(n); parts.push(b); };
  const u64 = (n) => { const b = Buffer.alloc(8); b.writeBigUInt64LE(BigInt(n)); parts.push(b); };
  const str = (s) => { const b = Buffer.from(s, 'utf8'); u64(b.length); parts.push(b); };
  parts.push(Buffer.from('GGUF', 'latin1'));
  u32(3); u64(tensors.length); u64(kv.length);
  for (const [k, type, v] of kv) {
    str(k); u32(type);
    if (type === T.STRING) str(v);
    else if (type === T.U32) u32(v);
    else if (type === T.I32) i32(v);
    else if (type === T.F32) f32(v);
    else if (type === T.BOOL) parts.push(Buffer.from([v ? 1 : 0]));
    else if (type === T.ARRAY) {
      const [it, list] = v;
      u32(it); u64(list.length);
      for (const x of list) { if (it === T.STRING) str(x); else if (it === T.I32) i32(x); else u32(x); }
    }
  }
  for (const name of tensors) { str(name); u32(2); u64(16); u64(16); u32(12); u64(0); }
  return Buffer.concat(parts);
}

// One brain: arch, names, and the shape keys under <arch>.
function brain({ arch, name, basename, size, ctx, blocks, embd, heads, kv, key, value, experts = 0, used = 0, every = 0, nextn = 0, ftype = 15, template = '{{ messages }}', extra = [], tensors = [] }) {
  const a = (k, type, v) => [`${arch}.${k}`, type, v];
  const keys = [
    ['general.architecture', T.STRING, arch],
    ['general.type', T.STRING, 'model'],
    ['general.name', T.STRING, name],
    ...(basename ? [['general.basename', T.STRING, basename]] : []),
    ...(size ? [['general.size_label', T.STRING, size]] : []),
    ['general.file_type', T.U32, ftype],
    ['general.quantization_version', T.U32, 2],
    a('context_length', T.U32, ctx),
    a('block_count', T.U32, blocks),
    a('embedding_length', T.U32, embd),
    a('attention.head_count', T.U32, heads),
    Array.isArray(kv) ? a('attention.head_count_kv', T.ARRAY, [T.I32, kv]) : a('attention.head_count_kv', T.U32, kv),
    a('attention.key_length', T.U32, key),
    ...(value ? [a('attention.value_length', T.U32, value)] : []),
    a('rope.freq_base', T.F32, 1000000),
    ...(experts ? [a('expert_count', T.U32, experts), a('expert_used_count', T.U32, used)] : []),
    ...(every ? [a('full_attention_interval', T.U32, every)] : []),
    ...(nextn ? [a('nextn_predict_layers', T.U32, nextn)] : []),
    ...extra,
    ['tokenizer.ggml.model', T.STRING, 'gpt2'],
    ['tokenizer.ggml.tokens', T.ARRAY, [T.STRING, ['<|endoftext|>', '<|im_start|>', '<|im_end|>', 'hello', 'world']]],
    ['tokenizer.chat_template', T.STRING, template]
  ];
  return gguf(keys, tensors);
}

const QWEN36 = (q, sizeLabel = '35B-A3B') => brain({ arch: 'qwen35moe', name: 'Qwen3.6-35B-A3B', basename: 'Qwen3.6', size: sizeLabel, ctx: 262144, blocks: 40, embd: 2048, heads: 16, kv: 2, key: 256, value: 256, experts: 256, used: 8, every: 4, nextn: 1, ftype: q, tensors: ['blk.0.attn_q.weight', 'blk.40.nextn.eh_proj.weight'] });
const CODER = brain({ arch: 'qwen3moe', name: 'Qwen3 Coder 30B A3B Instruct', ctx: 262144, blocks: 48, embd: 2048, heads: 32, kv: 4, key: 128, value: 128, experts: 128, used: 8, ftype: 17 });
const GPTOSS = brain({ arch: 'gpt-oss', name: 'Gpt Oss 20b', basename: 'gpt-oss', size: '20B', ctx: 131072, blocks: 24, embd: 2880, heads: 64, kv: 8, key: 64, value: 64, experts: 32, used: 4, ftype: 38, extra: [['gpt-oss.attention.sliding_window', T.U32, 128]] });
const QWEN3_8B = brain({ arch: 'qwen3', name: 'Qwen3 8B', basename: 'Qwen3', size: '8B', ctx: 40960, blocks: 36, embd: 4096, heads: 32, kv: 8, key: 128, value: 128, ftype: 7 });
const QWEN3_4B = brain({ arch: 'qwen3', name: 'Qwen3 4B Instruct 2507', basename: 'Qwen3', size: '4B', ctx: 262144, blocks: 36, embd: 2560, heads: 32, kv: 8, key: 128, value: 128, ftype: 15 });
const QWEN3_30B = brain({ arch: 'qwen3moe', name: 'Qwen3 30B A3B', basename: 'Qwen3', size: '30B-A3B', ctx: 40960, blocks: 48, embd: 2048, heads: 32, kv: 4, key: 128, value: 128, experts: 128, used: 8, ftype: 15 });
// A hybrid brain whose chat memory lives in only some layers, given per layer (Mamba layers keep none).
const GRANITE = brain({ arch: 'granitehybrid', name: 'Granite 4.0 H Small', basename: 'granite-4.0-h', size: 'Small', ctx: 131072, blocks: 40, embd: 4096, heads: 32, kv: Array.from({ length: 40 }, (_, i) => (i % 8 === 5 ? 8 : 0)), key: 128, experts: 72, used: 10, ftype: 15 });
// No shape: the header names no chat memory keys (an embedder-like file), so nothing can be sized.
const NOSHAPE = gguf([['general.architecture', T.STRING, 'nomic-bert'], ['general.name', T.STRING, 'nomic-embed-text-v1.5'], ['nomic-bert.context_length', T.U32, 2048], ['nomic-bert.block_count', T.U32, 12]]);

const put = (home, rel, buf, bytes) => {
  const f = path.join(homes, home, 'home', `${rel}.sparse-${bytes}`);
  fs.mkdirSync(path.dirname(f), { recursive: true });
  fs.writeFileSync(f, buf);
};
const manifest = (home, name, tag, digest, bytes) => {
  const f = path.join(homes, home, 'home', 'models', 'manifests', 'registry.ollama.ai', 'library', name, tag);
  fs.mkdirSync(path.dirname(f), { recursive: true });
  fs.writeFileSync(f, JSON.stringify({ schemaVersion: 2, mediaType: 'application/vnd.docker.distribution.manifest.v2+json', layers: [{ mediaType: 'application/vnd.ollama.image.model', digest: `sha256:${digest}`, size: bytes }, { mediaType: 'application/vnd.ollama.image.template', digest: `sha256:${'1'.repeat(64)}`, size: 1200 }] }, null, 1) + '\n');
};

for (const home of ['place', 'place-turbo']) {
  put(home, 'models/bob/coding/Qwen3.6-35B-A3B-UD-Q4_K_XL.gguf', QWEN36(15), 22360456160);
  put(home, 'models/bob/chat/Qwen3-4B-Instruct-2507-Q4_K_M.gguf', QWEN3_4B, 2497281120);
  put(home, 'hand/Qwen3-Coder-30B-A3B-Instruct-Q5_K_M.gguf', CODER, 21725891200);
  put(home, 'hand/gpt-oss-20b-MXFP4.gguf', GPTOSS, 12109566560);
  put(home, 'hand/Qwen3-8B-Q8_0.gguf', QWEN3_8B, 8709519040);
  put(home, 'hand/Qwen3-30B-A3B-Q4_K_M.gguf', QWEN3_30B, 18556686752);
  put(home, 'hand/nomic-embed-text-v1.5.f16.gguf', NOSHAPE, 274290560);
  const d = 'a1b2c3d4'.repeat(8);
  manifest(home, 'granite4', 'small-h', d, 19411369600);
  put(home, `models/blobs/sha256-${d}`, GRANITE, 19411369600);
}
// The same brain in a smaller quant, for place-turbo's Bob (catalogue id qwen3.6-35b-a3b-q3).
put('place-turbo', 'models/bob/coding/Qwen3.6-35B-A3B-UD-Q3_K_XL.gguf', QWEN36(12), 16845511648);
put('place-ollama', 'hand/Qwen3-8B-Q8_0.gguf', QWEN3_8B, 8709519040);
console.log('wrote the place homes\' brain files');
