// Records what Bob's n8n import makes of the workflows below (made up here; no community file is copied in), for
// tests/n8n_import.rs: node crates/brain/tests/n8n/record.mjs <bob>/app > crates/brain/tests/golden/n8n-import.json
import { pathToFileURL } from 'node:url';
import path from 'node:path';
const { importN8n } = await import(pathToFileURL(path.resolve(process.argv[2], 'public/n8n-import.js')).href);

const LC = '@n8n/n8n-nodes-langchain.';
let col = 0;
const step = (name, type, parameters = {}, extra = {}) => ({ name, type: type.includes('.') ? type : `n8n-nodes-base.${type}`, typeVersion: 1, position: [200 * col++ - 300, (col % 3) * 90 - 50], parameters, ...extra });
const main = (...outs) => ({ main: outs.map((names) => names.map((node) => ({ node, type: 'main', index: 0 }))) });
const chain = (...names) => Object.fromEntries(names.slice(0, -1).map((n, i) => [n, main([names[i + 1]])]));
const cases = [];
const add = (name, workflow, start) => { cases.push({ name, workflow, ...(start ? { start } : {}) }); col = 0; };
const go = () => step('Go', 'manualTrigger');
/// One step (or a few) after a page read, so formulas have something to point at.
const after = (name, ...steps) => add(name, { name, nodes: [go(), step('Page', 'httpRequest', { url: 'https://example.com' }), ...steps], connections: chain('Go', 'Page', ...steps.map((s) => s.name)) });
const starts = (name, type, parameters) => add(name, { nodes: [step('S', type, parameters), step('Page', 'httpRequest', { url: 'https://example.com' })], connections: chain('S', 'Page') });

add('news', {
  name: 'Morning news',
  nodes: [
    step('Every morning', 'scheduleTrigger', { rule: { interval: [{ field: 'days', triggerAtHour: 7, triggerAtMinute: 30 }] } }),
    step('Get page', 'httpRequest', { url: 'https://example.com/news', options: {} }),
    step('Keep words', 'set', { assignments: { assignments: [{ name: 'body', value: '={{ $json.data }}', type: 'string' }] } }),
    step('Has news?', 'if', { conditions: { combinator: 'and', conditions: [{ leftValue: '={{ $json.body }}', rightValue: '', operator: { type: 'string', operation: 'notEmpty' } }] } }),
    step('Sum up', `${LC}chainLlm`, { text: "={{ $('Keep words').item.json.body }}", messages: { messageValues: [{ message: 'Sum up the news in 3 lines.' }] } }),
    step('Model', `${LC}lmChatOpenAi`, { model: 'gpt-4o-mini' }),
    step('Mail it', 'gmail', { operation: 'send', sendTo: 'someone', message: '={{ $json.text }}' }),
    step('Sticky', 'stickyNote', { content: 'Reads the news every morning.' }),
    step('Old step', 'noOp', {}, { disabled: true })
  ],
  connections: { ...chain('Every morning', 'Get page', 'Keep words', 'Has news?', 'Sum up', 'Mail it'), Model: { ai_languageModel: [[{ node: 'Sum up', type: 'ai_languageModel', index: 0 }]] } }
});
const mix = {
  nodes: [
    go(), step('Inbox', 'emailReadImap'), step('Lines', 'splitInBatches', {}, { typeVersion: 3 }),
    step('Fetch', 'httpRequest', { url: '={{ $json.url }}' }), step('Post', 'httpRequest', { method: 'POST', url: 'https://example.com' }),
    step('Code', 'code', { jsCode: 'return items' }),
    step('Shout', 'set', { assignments: { assignments: [{ name: 'x', value: '={{ $json.text.toUpperCase() }}' }] } }),
    step('Pause', 'wait', { amount: 2, unit: 'days' }), step('Short pause', 'wait', { amount: 30 }, { typeVersion: 1.1 })
  ],
  connections: { Go: main(['Code']), Inbox: main(['Lines']), Lines: main(['Shout'], ['Fetch']), Fetch: main(['Lines', 'Short pause']), Code: main(['Post']), Shout: main(['Pause']) }
};
add('mix', mix);
add('mix-other-start', mix, 'Go');
add('mix-unknown-start', mix, 'Nobody');

// Starts.
const every = (interval) => ({ rule: { interval } });
for (const [k, r] of Object.entries({
  minutes15: [{ field: 'minutes', minutesInterval: 15 }], minute1: [{ field: 'minutes', minutesInterval: 1 }], minutes: [{ field: 'minutes' }], seconds: [{ field: 'seconds', secondsInterval: 30 }],
  hours: [{ field: 'hours', hoursInterval: 6 }], hour: [{ field: 'hours' }], weeks: [{ field: 'weeks', triggerAtDay: [1, 5], triggerAtHour: 9 }], weeks2: [{ field: 'weeks', weeksInterval: 2, triggerAtDay: [] }], weeksBare: [{ field: 'weeks' }],
  months: [{ field: 'months', triggerAtHour: 25, triggerAtMinute: 61 }], days3: [{ field: 'days', daysInterval: 3, triggerAtHour: 6 }, { field: 'hours' }], empty: [{}], none: []
})) starts(`time-${k}`, 'scheduleTrigger', every(r));
starts('time-bare', 'scheduleTrigger', {});
for (const e of ['0 8 * * 1-5', '*/10 * * * *', '*/2 * * * *', '15 */3 * * *', '30 6 * * *', '0 30 6 * * *', '5 7 * * 0,3,7', '0 9 1 * *', 'a b c', '', '0 9 * * MON', '0 9 * *', '0 99 * * 2'])
  starts(`cron ${e}`, 'scheduleTrigger', every([{ field: 'cronExpression', expression: e }]));
for (const [k, it] of Object.entries({ everyDay: { mode: 'everyDay', hour: 18, minute: 5 }, everyWeek: { mode: 'everyWeek', hour: 8, weekday: '3' }, everyHour: { mode: 'everyHour' }, everyMinute: { mode: 'everyMinute' }, everyX: { mode: 'everyX', value: 2, unit: 'hours' }, everyX2: { mode: 'everyX', value: 2, unit: 'minutes' }, custom: { mode: 'custom', cronExpression: '0 4 * * 6' }, month: { mode: 'everyMonth', hour: 3 } }))
  starts(`oldcron-${k}`, 'cron', { triggerTimes: { item: [it] } });
starts('oldcron-none', 'cron', {});
for (const p of [{}, { interval: 20, unit: 'minutes' }, { interval: 2, unit: 'hours' }, { interval: 1, unit: 'days' }, { interval: 600 }]) starts(`interval ${JSON.stringify(p)}`, 'interval', p);
starts('gmail', 'gmailTrigger', { filters: { sender: 'someone@example.com', q: 'invoice' } });
starts('gmail-formula', 'gmailTrigger', { filters: { sender: '={{ $json.x }}', subject: 'x' } });
starts('outlook', 'microsoftOutlookTrigger', {});
starts('folder', 'localFileTrigger', { triggerOn: 'folder', path: 'C:\\in', events: ['add'] });
starts('one-file', 'localFileTrigger', { triggerOn: 'file', path: '/data/in/list.csv', events: ['change'] });
starts('one-file-bare', 'localFileTrigger', { triggerOn: 'file', path: 'list.csv' });
starts('feed', 'rssFeedReadTrigger', { feedUrl: 'https://example.com/feed' });
starts('feed-formula', 'rssFeedReadTrigger', { feedUrl: '={{ 1 }}' });
for (const t of ['webhook', 'formTrigger', 'executeWorkflowTrigger', 'errorTrigger', 'googleSheetsTrigger', `${LC}chatTrigger`, 'start']) starts(`start-${t}`, t, {});

// Steps.
after('set-many', step('Fields', 'set', { assignments: { assignments: [{ name: '=a', value: 'one' }, { name: 'b', value: '={{ $json.data }} and {{ $json["content"] }}' }, { name: '', value: 'x' }, { name: 'n', value: 5 }, { name: 'o', value: { a: 1 } }] } }),
  step('Use', 'set', { fields: { values: [{ name: 'q', stringValue: "={{ $('Fields').item.json.b }}{{ $node[\"Fields\"].json[\"a\"] }}{{ $items(\"Fields\")[0].json.n }}" }, { name: 'rest', numberValue: 0 }, { name: 'old', stringValue: '={{ $json.text }}' }, { name: 'gone', booleanValue: false }] } }));
after('set-old', step('Fields', 'set', { values: { string: [{ name: 'a', value: 'x' }], number: [{ name: 'b', value: 3 }], boolean: 'odd' }, include: 'none' }), step('Use', 'set', { jsonOutput: '={"a": "{{ $json.data }}", "b": {{ $json.b }}}' }));
after('set-empty', step('Fields', 'set', {}), step('Use', 'editFields', { assignments: { assignments: [{ name: 'a', value: '={{ $json.data }}' }] } }));
after('formulas', step('F', 'set', { assignments: { assignments: ['={{ JSON.stringify($json.data) }}', '={{ $json.data.toString().trim() }}', '={{ $input.first().json.html }}', '={{ $json[0].body }}', '={{ $json?.data?.x }}', '={{ $json }}', '={{ "hi" }}', "={{ 'it' }}", '={{ 3.5 }}{{ true }}', '={{ $now.toISO() }}', '={{ $json.nope }}', "=a {{ $('Nobody').item.json.x }} b {{ 1 + 1 }}"].map((value, i) => ({ name: `f${i}`, value })) } }));
add('now', { nodes: [step('S', 'scheduleTrigger', {}), step('Day', 'dateTime', {}), step('T', 'set', { assignments: { assignments: [{ name: 'a', value: '={{ $now }} {{ new Date().getTime() }} {{ $json.currentDate }}' }] } })], connections: chain('S', 'Day', 'T') });
after('date-other', step('Day', 'dateTime', { operation: 'addToDate' }));
const test = (operation, rightValue = 'x', type = 'string', leftValue = '={{ $json.data }}') => ({ leftValue, rightValue, operator: { type, operation } });
after('if-ops', ...['equals', 'notEquals', 'contains', 'notContains', 'empty', 'notEmpty', 'exists', 'notExists', 'gt', 'lt', 'gte', 'lte', 'true', 'false', 'startsWith', 'endsWith', 'regex', 'notStartsWith', 'notEndsWith', 'notRegex', 'after']
  .map((o) => step(`If ${o}`, 'if', { conditions: { conditions: [test(o)] } })));
after('if-bool', step('A', 'if', { conditions: { conditions: [test('equals', false, 'boolean')] } }), step('B', 'if', { conditions: { conditions: [test('equals', true, 'boolean')] } }), step('C', 'if', { conditions: { conditions: [test('equals', null)] } }));
const ways = (name, type, p) => add(name, { nodes: [go(), step('Page', 'httpRequest', { url: 'https://example.com' }), step('T', type, p), ...['A', 'B', 'C', 'D'].map((n) => step(n, 'set', { assignments: { assignments: [{ name: 'v', value: '={{ $json.data }}' }] } }))], connections: { ...chain('Go', 'Page', 'T'), T: main(['A'], ['B'], ['C'], ['D']) } });
ways('if-and', 'if', { conditions: { combinator: 'and', conditions: [test('contains'), test('notContains', 'y'), test('gt', 4, 'number')] } });
ways('if-or', 'if', { conditions: { combinator: 'or', conditions: [test('contains'), test('notContains', 'y')] } });
ways('if-old', 'if', { conditions: { string: [{ value1: '={{ $json.data }}', operation: 'contains', value2: 'a' }], number: [{ value1: 3, value2: 4, operation: 'smallerEqual' }], boolean: [{ value1: true }] }, combineOperation: 'any' });
ways('if-none', 'if', {});
ways('filter', 'filter', { conditions: { conditions: [test('contains'), test('endsWith')] } });
ways('switch', 'switch', { rules: { values: [{ conditions: { conditions: [test('equals', 'a')] } }, { conditions: { conditions: [test('notEquals', 'b'), test('equals', 'c')] } }, {}] }, options: { fallbackOutput: 'extra' } });
ways('switch-old', 'switch', { value1: '={{ $json.data }}', dataType: 'string', rules: { rules: [{ value2: 'a', output: 1 }, { operation: 'notEqual', value2: 'b', output: 0 }, { value2: 'c', output: 1 }] }, fallbackOutput: 3 });
ways('switch-none', 'switch', {});
after('waits', step('W1', 'wait', {}), step('W2', 'wait', { amount: 0 }), step('W3', 'wait', { amount: 30, unit: 'minutes' }), step('W4', 'wait', { amount: 5 }), step('W5', 'wait', { resume: 'webhook' }));
after('stop', step('End', 'stopAndError', { errorMessage: '=Bad: {{ $json.data }}' }));
after('stop-bare', step('End', 'stopAndError', {}));
after('http', step('Q', 'httpRequest', { url: 'https://example.com/?a=1', sendQuery: true, queryParameters: { parameters: [{ name: 'q', value: 'x' }, { name: 'r' }, {}] }, authentication: 'genericCredentialType' }),
  step('Q2', 'httpRequest', { requestMethod: 'get', url: 'https://example.com', queryParametersUi: { parameter: [{ name: 'q', value: 2 }] }, sendHeaders: true }), step('Q3', 'httpRequest', { url: 'https://example.com', sendQuery: false, queryParameters: { parameters: [{ name: 'q', value: 'x' }] } }), step('Feed', 'rssFeedRead', { url: 'https://example.com/feed' }));
after('files', step('R', 'readWriteFile', { fileSelector: '/a/b.txt' }), step('R2', 'readBinaryFile', { filePath: '={{ $json.path }}' }), step('R3', 'readBinaryFiles', { fileSelector: '/a/*.txt' }), step('W', 'readWriteFile', { operation: 'write', fileName: '/a/out.txt' }), step('W2', 'writeBinaryFile', { fileName: '/a/out2.txt' }));
after('mail', step('All', 'gmail', { operation: 'getAll', filters: { sender: 'a@example.com' } }), step('One', 'gmail', { operation: 'get', messageId: '={{ $json.id }}' }), step('Bare', 'gmail', {}), step('Label', 'microsoftOutlook', { operation: 'addLabels' }), step('Send', 'emailSend', {}), step('List', 'microsoftOutlook', { operation: 'getAll' }));
after('passes', ...['noOp', 'merge', 'respondToWebhook', 'extractFromFile', 'readPDF', 'markdown', 'html', 'htmlExtract', 'convertToFile', 'moveBinaryData', 'aggregate', 'executionData', 'debugHelper'].map((t) => step(`P ${t}`, t)), step('Use', 'set', { assignments: { assignments: [{ name: 'a', value: '={{ $json.data }}' }] } }));
after('services', ...['executeCommand', 'ssh', 'function', 'functionItem', 'aiTransform', 'executeWorkflow', 'googleSheets', 'telegram', 'slack', 'microsoftTeams', 'notion', `${LC}toolWikipedia`, `${LC}vectorStoreQdrant`].map((t) => step(`X ${t.replace(LC, '')}`, t)), step('Use', 'set', { assignments: { assignments: [{ name: 'a', value: '={{ $json.anything }}' }] } }));
after('splits', step('S1', 'splitOut', { fieldToSplitOut: 'x' }), step('S2', 'itemLists', { operation: 'splitOutItems' }), step('S3', 'splitInBatches', {}), step('S4', 'itemLists', { operation: 'limit' }), step('Use', 'httpRequest', { url: '=https://example.com/{{ $json.id }}' }));

// AI.
after('ai', step('A1', `${LC}agent`, {}), step('A2', `${LC}agent`, { promptType: 'define', text: '=Read {{ $json.output }}', options: { systemMessage: 'Be short.' } }), step('A3', `${LC}chainSummarization`, {}), step('A4', `${LC}sentimentAnalysis`, { inputText: '={{ $json.text }}' }),
  step('A5', `${LC}informationExtractor`, { text: 'x', attributes: { attributes: [{ name: 'who' }, { name: 'when' }, {}] } }), step('A6', `${LC}informationExtractor`, {}), step('A7', `${LC}agent`, { promptType: 'define' }));
after('ai-direct', step('O1', `${LC}openAi`, { messages: { values: [{ content: 'You are kind.' }, { content: '={{ $json.data }}' }] } }), step('O2', 'openAi', { prompt: { messages: [{ content: 'Hello' }, { content: 'there' }] } }), step('O3', 'openAi', { resource: 'image' }), step('O4', `${LC}openAi`, { resource: 'audio' }), step('O5', `${LC}googleGemini`, { resource: 'file' }),
  step('O6', 'openAi', { resource: 'text', prompt: 'Say hi' }), step('O7', `${LC}anthropic`, { messages: { values: [{ message: 'only' }] } }, { onError: 'continueErrorOutput' }), step('O8', `${LC}chainRetrievalQa`, {}), step('O9', `${LC}ollama`, {}));
add('ai-tools', { nodes: [step('Chat', `${LC}chatTrigger`), step('Agent', `${LC}agent`, {}), step('Look up', `${LC}toolWikipedia`), step('Count', `${LC}toolCalculator`), step('Side', 'httpRequest', { url: 'x' }), step('Side start', 'executeWorkflowTrigger')],
  connections: { ...chain('Chat', 'Agent'), 'Side start': main(['Side']), 'Look up': { ai_tool: [[{ node: 'Agent', type: 'ai_tool', index: 0 }]] }, Count: { ai_tool: [[{ node: 'Agent', type: 'ai_tool', index: 0 }]] } } });
add('sorting', { nodes: [go(), step('Page', 'httpRequest', { url: 'https://example.com' }), step('Sort', `${LC}textClassifier`, { inputText: '={{ $json.data }}', categories: { categories: [{ category: 'Work' }, { category: 'Home' }, {}] } }), step('W', 'set', { assignments: { assignments: [{ name: 'a', value: 'w' }] } }), step('H', `${LC}textClassifier`, {})], connections: { ...chain('Go', 'Page', 'Sort'), Sort: main(['W'], ['H']) } });

// Wires.
const text = (name, value = '={{ $json.data }}') => step(name, 'set', { assignments: { assignments: [{ name: 'v', value }] } });
const page = () => step('Page', 'httpRequest', { url: 'https://example.com' }, { onError: 'continueErrorOutput' });
add('fan-out', { nodes: [go(), page(), text('A'), text('B'), text('C')], connections: { ...chain('Go', 'Page'), Page: main(['A', 'B', 'C'], ['C']) } });
add('fan-merge', { nodes: [go(), page(), text('A'), text('B'), step('M', 'merge'), text('End', "={{ $json.v }}{{ $('A').first().json.v }}")], connections: { Go: main(['Page']), Page: main(['A', 'B']), A: main(['M']), B: main(['M']), M: main(['End']) } });
add('fan-short', { nodes: [go(), page(), text('A'), step('M', 'merge'), text('End')], connections: { Go: main(['Page']), Page: main(['M', 'A']), A: main(['M']), M: main(['End']) } });
add('fan-if', { nodes: [go(), step('T', 'if', { conditions: { conditions: [test('contains', 'x', 'string', 'xy')] } }), text('A'), text('B')], connections: { Go: main(['T', 'B']), T: main(['A']) } });
add('fan-loop', { nodes: [go(), page(), step('L', 'splitInBatches', {}, { typeVersion: 3 }), text('In'), text('B'), text('Done')], connections: { ...chain('Go', 'Page'), Page: main(['L', 'B']), L: main(['Done'], ['In']), In: main(['L']) } });
add('round', { nodes: [go(), page(), text('A'), step('T', 'if', { conditions: { conditions: [test('contains')] } }), text('End')], connections: { ...chain('Go', 'Page', 'A', 'T'), T: main(['End'], ['Page']) } });
add('round-pass', { nodes: [go(), text('A', 'x'), step('N', 'noOp'), step('T', 'if', { conditions: { conditions: [test('contains')] } })], connections: { ...chain('Go', 'A', 'N', 'T'), T: main([], ['N']) } });
add('no-start', { nodes: [text('A', 'a'), text('B'), text('Alone', 'x'), step('Part', `${LC}lmChatOpenAi`), step('Off', 'noOp', {}, { disabled: true })], connections: { ...chain('A', 'B'), Off: main(['B']) } });
add('no-start-two', { nodes: [text('A', 'a'), text('B', 'b'), text('C')], connections: { A: main(['C']), B: main(['C']) } });
add('off-step', { nodes: [go(), page(), step('Off', 'code', {}, { disabled: true }), text('End')], connections: chain('Go', 'Page', 'Off', 'End') });
add('off-start', { nodes: [step('S', 'scheduleTrigger', {}, { disabled: true }), page(), text('End')], connections: chain('S', 'Page', 'End') });
add('empty', { nodes: [], connections: {} });
add('odd', { name: 5, nodes: [null, 3, { name: 'X' }, { name: 'X', type: 'n8n-nodes-base.noOp' }, { type: 'y' }, { name: 'Go', type: 'n8n-nodes-base.manualTrigger', parameters: 'odd', position: 'odd' }], connections: { Go: { main: [null, [{ node: 'X' }, { node: 'Zed' }, null, { node: 'Go' }]] }, X: null, Zed: main(['X']) } });
add('inside', { workflow: { name: 'Inside', nodes: [go(), page()], connections: chain('Go', 'Page') } });
add('stickies', { nodes: [go(), ...Array.from({ length: 125 }, (_, i) => step(`Note ${i}`, 'stickyNote', { content: i % 2 ? `note ${i}` : i }))], connections: {} });
add('too-many', { nodes: [go(), ...Array.from({ length: 125 }, (_, i) => text(`T${i}`, 'x'))], connections: chain('Go', ...Array.from({ length: 125 }, (_, i) => `T${i}`)) });
add('no-nodes', { a: 1 });
add('a-list', []);

const out = cases.map((c) => {
  try { return { ...c, ...importN8n(structuredClone(c.workflow), { id: 'rn8n', now: '12/22/2026', start: c.start || '' }) }; } catch (e) { return { ...c, error: e.message }; }
});
process.stdout.write(`[\n${out.map((x) => JSON.stringify(x)).join(',\n')}\n]\n`);
