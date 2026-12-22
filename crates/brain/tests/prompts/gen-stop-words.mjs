// Bob's stop and wait words (stop-words.js readStopWord) on a fixed list of messages, for agent::stop_words's test.
//   node crates/brain/tests/prompts/gen-stop-words.mjs <bob app folder> > crates/brain/tests/golden/stop-words.json
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const app = process.argv[2];
const { readStopWord } = await import(pathToFileURL(path.join(app, 'src', 'stop-words.js')).href);
const words = ['stop', 'Stop!', 'STOP.', 'no', 'No.', 'nope', 'no no', 'nooo', 'no, stop', 'no no no stop', 'wait', 'wait wait', 'hold on', 'hold on a sec', 'hang on', 'one sec', 'just a moment', 'give me a minute', 'wait a minute', 'wait 10 minutes', 'wait 2 seconds', 'pause for an hour', 'pause for half an hour', 'give me a couple of minutes', 'give me a few mins', 'delay it 5 min', 'do it in 20 minutes', 'wait 1.5 hours', 'wait 30 hours', 'wait 2 days', 'later', 'not now', 'park it', 'put it on hold', 'maybe later', "that'll do", 'enough', "that's enough now", 'wrap it up', 'stop after this step', 'go on', 'carry on', 'ok go ahead', 'false alarm, carry on', 'resume', 'keep going please', 'what are you doing', 'wtf', 'what the fuck', 'oh no', 'shit', 'omg', 'cancel', 'cancel it please', 'abort the job', 'never mind', 'nvm', 'forget it', 'belay that order', "don't", "don't do that", 'scrap that', 'hey bob stop it', 'ok stop now', 'halt', 'quit', 'kill it', 'stand by', 'freeze', 'hold it', 'hold up', 'pause', 'pause it', '🛑 stop', 'stop 🙏', '“stop”', 'Don’t', "don't stop the server", 'how do I pause a video?', 'wait for the download, then install it', 'stop\nnow', 'please stop what you are doing right now thanks a lot bob ok', 'a'.repeat(81), '', '   ', 'go', 'do it', 'all yours', "it's ok, go on", 'whoa whoa what are you doing'];
const out = [];
for (const text of words) for (const asking of [false, true]) out.push({ text, asking, word: readStopWord(text, { asking }) });
process.stdout.write(`${JSON.stringify(out, null, 1)}\n`);
