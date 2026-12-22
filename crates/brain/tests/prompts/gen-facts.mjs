// Bob's answers on links in a message (web.js) and on Facts first (facts-first.js), for src/agent/facts.rs's test.
//   node crates/brain/tests/prompts/gen-facts.mjs <bob app folder> > crates/brain/tests/golden/facts.json
// Each answer is Bob's own exported function, called as his loop calls it. The Rust port must give the same answer for
// every entry.
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const app = process.argv[2];
if (!app) { console.error('usage: gen-facts.mjs <bob app folder>'); process.exit(2); }
const src = (f) => import(pathToFileURL(path.join(app, 'src', f)).href);
const web = await src('web.js');
const facts = await src('facts-first.js');
const words = await src('brain-words.js');

const TEXTS = [
  '', 'hello', 'Hi Bob!', 'thanks a lot', 'Check out github.com/name/project please', 'Read https://docs.example.org/guide and sum it up.',
  'Look at https:/one.example.com/a (one slash)', 'two links: https://a.example.com/x, and b.example.net/y.', 'see example.com.', 'mail me at me@example.com',
  'the file notes.txt', 'open C:\\work\\plan.docx', 'https://example', 'http://localhost:8080/admin', 'HTTPS://Ex.Example.COM/Path?q=1#top', 'www.example.io/page)',
  'news on bbc.co.uk today?', 'look at ./src/app.js', 'a link in brackets [https://x.example.dev/a]', 'go to "example.org/quote" now', 'a.b.c.d.wiki/z',
  'What does that page say?', 'Can you check the repo I sent you earlier?', 'what about the link?', 'summarise the article', 'Tell me about it from before',
  'Who invented the telephone?', 'Who is the current president of France?', 'What is the capital of Australia?', 'How many people live in Tokyo?',
  'When was the Eiffel Tower built?', 'What do you think about cats?', 'how are you', 'What is 2+2?', '2 + 2 =', 'Write a poem about the sea',
  'Write a poem about the sea?', 'Did you save the file?', 'Why did you do that?', 'What is in my documents folder?', 'What is the latest version of Python?',
  'Is it true that bats are blind?', 'What are the free plan limits for GitHub Actions?', 'explain who wrote Hamlet', 'look it up: the population of Peru',
  'Summarise report.pdf for me', 'What does my CV say about Python?', 'What is the price of gold today', 'I need to know when the deadline is',
  'Where is the nearest station?', 'Why is the sky blue?', 'Can you tell me about the history of Rome?', 'fact-check this: the moon is made of cheese',
  'Which version of Node is current?', 'what is the record for the 100m', 'Translate this into French: who are you?', 'make a list of the rules of chess?'
];
const ANSWERS = ['', 'The capital is Canberra.', 'From memory, it was Bell, but I could not verify it.', 'This is unverified.', "I couldn't check that.",
  'No source backs this.', 'Paris (not checked).', 'It is 42.'];
const TURNS = [
  [],
  [{ role: 'tool', tool_name: 'web_search', content: '1. A result\n   https://a.example.com/\n   words' }],
  [{ role: 'tool', tool_name: 'web_search', content: 'No results (or the search pages changed). Try different words.' }],
  [{ role: 'tool', tool_name: 'fetch_page', content: 'Error: fetch failed' }],
  [{ role: 'tool', name: 'fetch_page', content: 'Page words' }],
  [{ role: 'tool', tool_name: 'read_file', content: 'file words' }],
  [{ role: 'tool', tool_name: 'web_search', content: 'The search pages are blocking this computer right now.' }, { role: 'tool', tool_name: 'fetch_page', content: '(Not run: x)' }],
  [{ role: 'tool', tool_name: 'osint_lookup', content: 'Not run: nope' }, { role: 'assistant', content: 'hi' }]
];
const EARLIER = [
  [],
  [{ role: 'user', content: 'Look at https://docs.example.org/guide' }, { role: 'assistant', content: 'ok' }],
  [{ role: 'user', content: 'see example.com/a', text: 'see example.com/a' }, { role: 'user', content: 'thanks' }],
  [{ role: 'user', content: 'x', text: 'see b.example.net/q' }],
  [1, 2, 3, 4, 5].map((n) => ({ role: 'user', content: n === 1 ? 'https://old.example.com/' : `message ${n}` }))
];
const out = {
  texts: TEXTS.map((t) => ({ text: t, links: web.findLinks(t, 2), first: web.findLinks(t, 1), refers: web.refersToLink(t), askKind: facts.askKind(t), local: facts.localAsk(t), unchecked: facts.saysUnchecked(t), linkKey: words.linkKey(t), turns: EARLIER.map((e) => web.linkTurn(t, e)) })),
  answers: ANSWERS.map((a) => ({ text: a, unchecked: facts.saysUnchecked(a) })),
  turns: TURNS.map((msgs) => ({ msgs, looked: facts.lookedUpWeb(msgs, 0), sourced: facts.webSourceRead(msgs, 0) })),
  factsFor: ['off', 'high', 'all', 'nonsense', null].flatMap((mode) => ['low', 'medium', 'high', 'extreme'].flatMap((effort) => [true, false].map((searchReady) => ({ mode, effort, searchReady, on: facts.factsFirstFor({ factsFirst: mode }, { effort }, 'Who invented the telephone?', { searchReady }) }))))
};
console.log(JSON.stringify(out, null, 1));
