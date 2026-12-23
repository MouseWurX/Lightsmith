// A stand-in for stable-diffusion.cpp's sd-cli in prompt recordings (painter.sdcpp.exe = Node, preArgs = this file).
// It prints sd-cli's step lines and writes a tiny real file where -o says: a PNG for pictures, a WebM header for
// clips (-M vid_gen). No model, no graphics card.
import fs from 'node:fs';

const args = process.argv.slice(2);
const out = args[args.indexOf('-o') + 1];
const video = args.includes('vid_gen');
const png = Buffer.from('89504e470d0a1a0a0000000d4948445200000001000000010806000000' + '1f15c4890000000d49444154789c6360000000000500010d0a2db40000000049454e44ae426082', 'hex');
const webm = Buffer.from('1a45dfa39f4286810142f7810142f2810442f381084282847765626d', 'hex');
// The first step alone, then the rest in one piece a moment later, so the progress Bob reads is the same every run.
process.stdout.write('  |====| 1/8 - 0.10s/it\n');
setTimeout(() => {
  process.stdout.write([2, 3, 4, 5, 6, 7, 8].map((i) => `  |====| ${i}/8 - 0.10s/it\n`).join(''));
  fs.writeFileSync(out, video ? webm : png);
}, 100);
