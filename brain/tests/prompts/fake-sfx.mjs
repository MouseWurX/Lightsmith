// A stand-in for bob-audio.py in prompt recordings (audio.python = Node, audio.script = this file). It reads the job
// on stdin as bob-audio.py does, prints its PROGRESS and DONE lines, and writes a tiny WAV where the job says.
import fs from 'node:fs';

let raw = '';
process.stdin.on('data', (d) => { raw += d; });
process.stdin.on('end', () => {
  const job = JSON.parse(raw);
  const wav = Buffer.alloc(44);
  wav.write('RIFF', 0, 'latin1'); wav.writeUInt32LE(36, 4); wav.write('WAVEfmt ', 8, 'latin1');
  wav.writeUInt32LE(16, 16); wav.writeUInt16LE(1, 20); wav.writeUInt16LE(1, 22); wav.writeUInt32LE(16000, 24);
  wav.writeUInt32LE(32000, 28); wav.writeUInt16LE(2, 32); wav.writeUInt16LE(16, 34); wav.write('data', 36, 'latin1');
  for (let i = 1; i <= 4; i++) process.stdout.write(`PROGRESS ${i}/4\n`);
  fs.writeFileSync(job.out, wav);
  process.stdout.write(`DONE ${job.out}\n`);
});
