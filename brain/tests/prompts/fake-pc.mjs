// Loaded into Bob's brain by the prompt recorder (node --import), so his prompts never carry the real computer's
// readings:
// - The clock. Bob reads the time for his prompts with `new Date()` (brain.js now()), so `new Date()` with no
//   arguments reads the frozen time in LS_CLOCK_FILE (milliseconds since 1970) instead of the computer's clock.
//   Date.now() runs at the real pace but starts from the frozen time (so a day Bob writes from it, like the date on a
//   memory line, is the recording's day, not the day it was recorded), and dates made from a value are left alone,
//   so timers and waits behave as usual. The fake
//   model server may move the frozen time on (LS_CLOCK_STEP_MS), which shows whether a prompt reads the time once per
//   turn or on every step.
// - The memory. The "Right now" line names the RAM in use (brain-words.js realState): os.totalmem and os.freemem
//   answer LS_RAM_TOTAL and LS_RAM_FREE (bytes). BOB_FREE_MEM_GB, Bob's own test key, is set to match by record.mjs.
import fs from 'node:fs';
import os from 'node:os';
import { syncBuiltinESMExports } from 'node:module';

const file = process.env.LS_CLOCK_FILE;
const Real = Date;
const frozen = () => { try { return Number(fs.readFileSync(file, 'utf8')); } catch { return Real.now(); } };
const offset = file ? frozen() - Real.now() : 0;
class FrozenDate extends Real {
  constructor(...a) { if (a.length) super(...a); else super(frozen()); }
  static now() { return Real.now() + offset; }
}
if (file) globalThis.Date = FrozenDate;

if (process.env.LS_RAM_TOTAL) {
  os.totalmem = () => Number(process.env.LS_RAM_TOTAL);
  os.freemem = () => Number(process.env.LS_RAM_FREE);
  syncBuiltinESMExports();
}
