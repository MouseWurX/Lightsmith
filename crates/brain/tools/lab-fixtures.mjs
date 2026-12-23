// Writes the brain files of the parity home lab-brains (tests/homes/lab-brains/home/own/...): GGUF headers shaped
// like real brains (made of experts, dense, with their own guesser, full size), a picture reader, with every tensor
// named and sized but no weights. Each is saved as "<name>.sparse-<bytes>", which the parity test copies as <name>
// stretched to the real file's size without writing it, so the Lab's facts and sizes read as for a real brain.
//   node crates/brain/tools/lab-fixtures.mjs
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const homes = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'tests', 'homes');
const T = { U32: 4, F32: 6, BOOL: 7, STRING: 8, ARRAY: 9 };
// ggml types: [values per block, bytes per block], for laying the tensors out one after another.
const BLOCK = { 0: [1, 4], 1: [1, 2], 8: [32, 34], 12: [256, 144], 14: [256, 210], 30: [1, 2] };

function gguf(kv, tensors) {
  const parts = [];
  const u32 = (n) => { const b = Buffer.alloc(4); b.writeUInt32LE(n); parts.push(b); };
  const u64 = (n) => { const b = Buffer.alloc(8); b.writeBigUInt64LE(BigInt(n)); parts.push(b); };
  const str = (s) => { const b = Buffer.from(s, 'utf8'); u64(b.length); parts.push(b); };
  parts.push(Buffer.from('GGUF', 'latin1'));
  u32(3); u64(tensors.length); u64(kv.length);
  for (const [k, type, v] of kv) {
    str(k); u32(type);
    if (type === T.STRING) str(v);
    else if (type === T.U32) u32(v);
    else if (type === T.F32) { const b = Buffer.alloc(4); b.writeFloatLE(v); parts.push(b); }
    else if (type === T.BOOL) parts.push(Buffer.from([v ? 1 : 0]));
    else if (type === T.ARRAY) { const [it, list] = v; u32(it); u64(list.length); for (const x of list) { if (it === T.STRING) str(x); else u32(x); } }
  }
  let off = 0;
  for (const [name, dims, type] of tensors) {
    str(name); u32(dims.length); for (const d of dims) u64(d); u32(type); u64(off);
    const [per, bytes] = BLOCK[type];
    off += Math.ceil(((dims[0] / per) * bytes * dims.slice(1).reduce((a, n) => a * n, 1)) / 32) * 32;
  }
  return Buffer.concat(parts);
}
const layers = (n, per) => Array.from({ length: n }, (_, i) => per.map(([name, dims, type]) => [`blk.${i}.${name}`, dims, type])).flat();
function brain({ arch, name, ft, blocks, ctx = 40960, experts = 0, used = 0, nextn = 0, embd, tensors }) {
  const a = (k, type, v) => [`${arch}.${k}`, type, v];
  return gguf([
    ['general.architecture', T.STRING, arch], ['general.name', T.STRING, name], ['general.file_type', T.U32, ft],
    a('context_length', T.U32, ctx), a('block_count', T.U32, blocks), a('embedding_length', T.U32, embd),
    a('attention.head_count_kv', T.U32, 4), a('attention.key_length', T.U32, 128),
    ...(experts ? [a('expert_count', T.U32, experts), a('expert_used_count', T.U32, used)] : []),
    ...(nextn ? [a('nextn_predict_layers', T.U32, nextn)] : []),
    ['tokenizer.ggml.tokens', T.ARRAY, [T.STRING, ['<|endoftext|>', 'hello']]],
    ['tokenizer.chat_template', T.STRING, '{{ messages }}']
  ], tensors);
}

const MOE = brain({ arch: 'qwen3moe', name: 'Qwen3 30B A3B', ft: 15, blocks: 48, experts: 128, used: 8, embd: 2048, tensors: [
  ['token_embd.weight', [2048, 151936], 12],
  ...layers(48, [['attn_q.weight', [2048, 4096], 12], ['ffn_gate_inp.weight', [2048, 128], 0], ['ffn_gate_exps.weight', [2048, 768, 128], 12], ['ffn_up_exps.weight', [2048, 768, 128], 12], ['ffn_down_exps.weight', [768, 2048, 128], 14]]),
  ['output.weight', [2048, 151936], 14]
] });
const DENSE = brain({ arch: 'qwen3', name: 'Qwen3 4B', ft: 15, blocks: 36, embd: 2560, tensors: [
  ['token_embd.weight', [2560, 151936], 12],
  ...layers(36, [['attn_q.weight', [2560, 4096], 12], ['ffn_up.weight', [2560, 9728], 12], ['ffn_down.weight', [9728, 2560], 14]])
] });
const MTP = brain({ arch: 'qwen35moe', name: 'Qwen3.6-35B-A3B', ft: 12, blocks: 41, ctx: 262144, experts: 256, used: 8, nextn: 1, embd: 2048, tensors: [
  ['token_embd.weight', [2048, 248320], 14],
  ...layers(40, [['ffn_gate_exps.weight', [2048, 512, 256], 12], ['ffn_down_exps.weight', [512, 2048, 256], 14]]),
  ['blk.40.nextn.eh_proj.weight', [4096, 2048], 12]
] });
const FULL = brain({ arch: 'llama', name: 'Tiny Full', ft: 32, blocks: 2, embd: 64, tensors: [['token_embd.weight', [64, 32000], 30], ...layers(2, [['ffn_up.weight', [64, 256], 30]])] });
const MADE = brain({ arch: 'qwen3', name: 'Made Small', ft: 7, blocks: 28, embd: 2048, tensors: [['token_embd.weight', [2048, 151936], 8], ...layers(28, [['ffn_up.weight', [2048, 6144], 8]])] });
const READER = gguf([['general.architecture', T.STRING, 'clip'], ['clip.has_vision_encoder', T.BOOL, true], ['clip.has_audio_encoder', T.BOOL, false], ['general.file_type', T.U32, 1]], [['v.patch_embd.weight', [14, 14, 3, 1152], 1], ['mm.0.weight', [1152, 2048], 1]]);

const put = (home, rel, buf, bytes) => {
  const f = path.join(homes, home, 'home', `${rel}.sparse-${bytes}`);
  fs.mkdirSync(path.dirname(f), { recursive: true });
  fs.writeFileSync(f, buf);
};
put('lab-brains', 'own/qwen3-30b-a3b-q4_k_m.gguf', MOE, 18556686752);
put('lab-brains', 'own/qwen3-30b-a3b-mmproj-f16.gguf', READER, 880000000);
put('lab-brains', 'own/qwen3-4b-q4_k_m.gguf', DENSE, 2497281120);
put('lab-brains', 'own/qwen3.6-35b-a3b-q3.gguf', MTP, 16845511648);
put('lab-brains', 'own/tiny-full-bf16.gguf', FULL, 1200000000);
put('lab-brains', 'models/bob/lab/made-small.gguf', MADE, 2175000000);

// The plan homes (lab-plans, lab-plans-bare): full-size brains small enough for the ladder and the home ways, a big
// full-size brain made of experts, one that groups its experts, and a reader that both sees and hears.
const MOE_SMALL_FULL = brain({ arch: 'qwen3moe', name: 'Small Experts F16', ft: 1, blocks: 8, experts: 32, used: 4, embd: 1024, tensors: [
  ['token_embd.weight', [1024, 151936], 1],
  ...layers(8, [['ffn_gate_inp.weight', [1024, 32], 0], ['ffn_up_exps.weight', [1024, 512, 32], 1], ['ffn_down_exps.weight', [512, 1024, 32], 1]])
] });
const MOE_BIG_FULL = brain({ arch: 'qwen3moe', name: 'Big Experts BF16', ft: 32, blocks: 48, experts: 128, used: 8, embd: 2048, tensors: [
  ['token_embd.weight', [2048, 151936], 30],
  ...layers(48, [['ffn_gate_inp.weight', [2048, 128], 0], ['ffn_up_exps.weight', [2048, 768, 128], 30], ['ffn_down_exps.weight', [768, 2048, 128], 30]])
] });
const GROUPED = gguf([
  ['general.architecture', T.STRING, 'deepseek2'], ['general.name', T.STRING, 'Grouped Experts'], ['general.file_type', T.U32, 15],
  ['deepseek2.block_count', T.U32, 4], ['deepseek2.embedding_length', T.U32, 1024], ['deepseek2.expert_count', T.U32, 64],
  ['deepseek2.expert_used_count', T.U32, 6], ['deepseek2.expert_group_count', T.U32, 8]
], [['token_embd.weight', [1024, 32000], 12], ...layers(4, [['ffn_up_exps.weight', [1024, 256, 64], 12]])]);
const DENSE_FULL = brain({ arch: 'qwen3', name: 'Dense F16', ft: 1, blocks: 4, embd: 1024, tensors: [['token_embd.weight', [1024, 151936], 1], ...layers(4, [['ffn_up.weight', [1024, 4096], 1]])] });
const READER_AV = gguf([['general.architecture', T.STRING, 'clip'], ['clip.has_vision_encoder', T.BOOL, true], ['clip.has_audio_encoder', T.BOOL, true], ['general.file_type', T.U32, 1]], [['v.patch_embd.weight', [14, 14, 3, 1152], 1], ['a.conv1d.0.weight', [3, 128, 1280], 1], ['mm.0.weight', [1152, 2048], 1]]);
put('lab-plans', 'own/experts-q4.gguf', MOE, 18556686752);
put('lab-plans', 'own/experts-mmproj.gguf', READER_AV, 900000000);
put('lab-plans', 'own/small-experts-f16.gguf', MOE_SMALL_FULL, 8000000000);
put('lab-plans', 'own/small-experts-mmproj.gguf', READER, 880000000);
put('lab-plans', 'own/big-experts-bf16.gguf', MOE_BIG_FULL, 61000000000);
put('lab-plans', 'own/grouped-q4.gguf', GROUPED, 9000000000);
put('lab-plans', 'own/dense-f16.gguf', DENSE_FULL, 8000000000);
put('lab-plans', 'own/dense-q4.gguf', DENSE, 2497281120);
put('lab-plans-bare', 'own/dense-f16.gguf', DENSE_FULL, 8000000000);
put('lab-plans-bare', 'own/experts-q4.gguf', MOE, 18556686752);

// The usage homes (lab-usage, lab-usage-old): a full-size brain whose router has a bias (so its experts can be
// switched off in the file), with one layer's bias in a type the switch can't write and one that isn't a single row.
const SWITCH = brain({ arch: 'gpt-oss', name: 'Switch Experts F16', ft: 1, blocks: 4, experts: 32, used: 4, embd: 1024, tensors: [
  ['token_embd.weight', [1024, 32000], 1],
  ...layers(3, [['ffn_gate_inp.weight', [1024, 32], 0], ['ffn_gate_inp.bias', [32], 0], ['ffn_up_exps.weight', [1024, 512, 32], 1]]),
  ['blk.3.ffn_gate_inp.bias', [32], 8], ['blk.3.ffn_gate_inp.bias.extra', [32], 0], ['blk.3.ffn_up_exps.weight', [1024, 512, 32], 1]
] });
const NO_BIAS = brain({ arch: 'gpt-oss', name: 'Odd Bias F16', ft: 1, blocks: 2, experts: 16, used: 2, embd: 1024, tensors: [
  ['token_embd.weight', [1024, 32000], 1], ['blk.0.ffn_gate_inp.bias', [16, 2], 0], ['blk.1.ffn_gate_inp.bias', [16], 8],
  ...layers(2, [['ffn_up_exps.weight', [1024, 512, 16], 1]])
] });
put('lab-usage', 'own/switch-f16.gguf', SWITCH, 60000000000);
put('lab-usage', 'own/odd-bias-f16.gguf', NO_BIAS, 30000000000);
put('lab-usage', 'own/experts-q4.gguf', MOE, 18556686752);
put('lab-usage', 'own/empty-peek.gguf', MOE, 18556686752);
put('lab-usage', 'own/marked-peek.gguf', MOE, 18556686752);
put('lab-usage', 'own/no-brain-peek.gguf', MOE_SMALL_FULL, 8000000000);
put('lab-usage', 'own/small-experts-f16.gguf', MOE_SMALL_FULL, 8000000000);
put('lab-usage', 'own/dense-q4.gguf', DENSE, 2497281120);
put('lab-usage-old', 'own/switch-f16.gguf', SWITCH, 60000000000);
put('lab-usage-old', 'own/dense-q4.gguf', DENSE, 2497281120);

// The home ways' home (lab-home): relatives of one full-size brain to mix and stack, and brains that differ from it in
// kind, in height, in vocabulary, and in keeping one setting per layer.
const denseKv = (blocks, extra = []) => [
  ['general.architecture', T.STRING, 'qwen3'], ['general.name', T.STRING, 'Dense F16'], ['general.file_type', T.U32, 1],
  ['qwen3.block_count', T.U32, blocks], ['qwen3.embedding_length', T.U32, 1024], ...extra
];
const denseTensors = (blocks, vocab = 151936) => [['token_embd.weight', [1024, vocab], 1], ...layers(blocks, [['attn_q.weight', [1024, 1024], 1], ['ffn_up.weight', [1024, 4096], 1]]), ['output_norm.weight', [1024], 0]];
const RELATIVE = gguf(denseKv(4), denseTensors(4));
const TALLER = gguf(denseKv(6), denseTensors(6));
const VOCAB = gguf(denseKv(4), denseTensors(4, 32000));
const PER_LAYER = gguf(denseKv(4, [['qwen3.feed_forward_length', T.ARRAY, [T.U32, [4096, 4096, 2048, 2048]]], ['tokenizer.ggml.scores', T.ARRAY, [T.U32, [1, 2, 3, 4]]]]), denseTensors(4));
put('lab-home', 'own/dense-a-f16.gguf', RELATIVE, 3000000000);
put('lab-home', 'own/dense-b-f16.gguf', RELATIVE, 3000000000);
put('lab-home', 'own/dense-parent-f16.gguf', RELATIVE, 3000000000);
put('lab-home', 'own/taller-f16.gguf', TALLER, 4500000000);
put('lab-home', 'own/vocab-f16.gguf', VOCAB, 2500000000);
put('lab-home', 'own/per-layer-f16.gguf', PER_LAYER, 3000000000);
put('lab-home', 'own/tiny-full.gguf', FULL, 70000000);
put('lab-home', 'own/dense-big-f16.gguf', DENSE_FULL, 12000000000);
put('lab-home', 'own/dense-q4.gguf', DENSE, 2497281120);
console.log('wrote the Lab homes\' brain files');
