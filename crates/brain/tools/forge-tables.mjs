// Writes crates/brain/data/forge-tables.json: the fixed tables the Forge, the Forge console and Rented brains build their
// answers from (lab-forge.js, lab-console.js, lab-estimate.js, public/lab-thinking-paths.js, rental.js), read from a Bob
// checkout so the Rust port uses exactly the same words. Run it again whenever Bob changes them, then record the
// parity answers again:
//   node crates/brain/tools/forge-tables.mjs <bob>/app
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL, fileURLToPath } from 'node:url';

const app = path.resolve(process.argv[2] || process.env.BOB_APP || '');
if (!fs.existsSync(path.join(app, 'src', 'server.js'))) { console.error('usage: node brain/tools/forge-tables.mjs <bob>/app'); process.exit(1); }
const out = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'data');
const load = (rel) => import(pathToFileURL(path.join(app, rel)).href);

const forge = await load('src/lab-forge.js');
const con = await load('src/lab-console.js');
const est = await load('src/lab-estimate.js');
const paths = await load('public/lab-thinking-paths.js');
const rental = await load('src/rental.js');

const tables = {
  forge: {
    methods: forge.METHODS,
    leftOut: forge.LEFT_OUT,
    teachJobs: forge.TEACH_JOBS,
    prefKinds: forge.PREF_KINDS,
    forgeKey: forge.FORGE_KEY,
  },
  thinking: {
    paths: paths.PATHS.map((p) => ({ name: p.name, style: p.style })),
    clashes: paths.CLASHES,
    personality: Object.fromEntries(Object.entries(paths.PERSONALITY).map(([k, rows]) => [k, rows.map(([id]) => id)])),
    teach: paths.TEACH.map(([id]) => id),
  },
  estimate: { rates: est.RENTED_RATES, bobLessons: est.BOB_LESSONS },
  console: { help: con.HELP, setup: con.SETUP, channels: con.CHANNELS },
  rent: {
    cards: rental.CARDS,
    services: rental.SERVICES,
    cardCounts: rental.CARD_COUNTS,
    defaultCaps: rental.DEFAULT_CAPS,
    prefix: rental.RENT_PREFIX,
  },
};
fs.writeFileSync(path.join(out, 'forge-tables.json'), JSON.stringify(tables, null, 1) + '\n');
console.log('wrote', path.join(out, 'forge-tables.json'));
