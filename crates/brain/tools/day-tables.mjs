// Writes crates/brain/data/day-tables.json: the fixed tables (names, levels, lists, labels) the games, Adventure, everyday,
// files, app and rooms reads build their answers from, read from a Bob checkout so the Rust port uses exactly the same
// words. Run it again whenever Bob changes them, then record the parity answers again:
//   node crates/brain/tools/day-tables.mjs <bob>/app
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL, fileURLToPath } from 'node:url';

const app = path.resolve(process.argv[2] || process.env.BOB_APP || '');
if (!fs.existsSync(path.join(app, 'src', 'server.js'))) { console.error('usage: node brain/tools/day-tables.mjs <bob>/app'); process.exit(1); }
const out = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'data');
const load = (rel) => import(pathToFileURL(path.join(app, rel)).href);

const games = await load('src/games.js');
const more = await load('src/games-more.js');
const plus = await load('src/games-plus.js');
const words = await load('src/games-words.js');
const trivia = await load('src/games-trivia.js');
const cw = await load('src/games-crossword.js');
const sudoku = await load('src/games-sudoku.js');
const small = await load('src/games-small.js');
const moreWords = await load('src/games-more-words.js');
const adventure = await load('src/adventure.js');
const table = await load('src/adventure-table.js');
const bestiary = await load('src/bestiary.js');
const everyday = await load('src/everyday.js');
const checkins = await load('src/checkin-settings.js');
const profiles = await load('src/profiles.js');

const tables = {
  games: {
    games: games.GAMES, talk: games.TALK, levels: more.LEVELS, hasLevel: games.HAS_LEVEL, hasDaily: games.HAS_DAILY,
    shelves: words.SHELVES, kinds: words.KINDS, twoPlayer: plus.TWO_PLAYER, plusGames: Object.keys(plus.PLUS_GAMES),
    questions: games.QUESTIONS, lives: games.LIVES, tries: games.TRIES, storyRounds: games.STORY_ROUNDS,
    cols: more.COLS, rows: more.ROWS, sea: more.SEA, fleet: more.FLEET, triviaShelves: trivia.TRIVIA_SHELVES,
    sudokuLevels: sudoku.LEVELS, noughtsLevels: small.NOUGHTS_LEVELS, pegs: small.PEGS, colours: small.COLOURS,
    riddles: moreWords.RIDDLES.map((r) => r[0]), riddleTries: plus.RIDDLE_TRIES,
    crossword: { blocks: cw.BLOCKS, slots: cw.SLOTS.map((s) => ({ id: s.id, num: s.num, dir: s.dir, cells: cw.cells(s) })) }
  },
  adventure: {
    starts: Object.entries(adventure.STARTS).map(([id, s]) => ({ id, ...s })), extraIds: adventure.EXTRA_IDS,
    rules: table.RULES, difficulties: table.DIFFICULTY, badges: table.BADGES, enemies: bestiary.ENEMIES
  },
  everyday: {
    weatherWords: everyday.WEATHER_WORDS, placeMax: everyday.PLACE_MAX, checks: checkins.CHECKS, how: checkins.HOW,
    maxOwn: checkins.MAX_OWN, ownLen: checkins.OWN_LEN, maxProfiles: profiles.MAX_PROFILES
  }
};

fs.mkdirSync(out, { recursive: true });
fs.writeFileSync(path.join(out, 'day-tables.json'), JSON.stringify(tables, null, 1) + '\n');
console.log(`wrote ${path.join(out, 'day-tables.json')}`);
