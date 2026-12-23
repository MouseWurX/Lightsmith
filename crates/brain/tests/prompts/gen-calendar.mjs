// Bob's answers on made-up calendars (calendar-read.js), for src/agent/calendar.rs's test.
//   node crates/brain/tests/prompts/gen-calendar.mjs <bob app folder> > crates/brain/tests/golden/calendar.json
// Each case is an .ics text and a span; the answer is Bob's own parseIcs, eventsBetween and sayEvents, in UTC (the
// tests have no zone folder, so only UTC zones can match), or the error they throw. The Rust port must give the same.
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const app = process.argv[2];
if (!app) { console.error('usage: gen-calendar.mjs <bob app folder>'); process.exit(2); }
const cal = await import(pathToFileURL(path.join(app, 'src', 'calendar-read.js')).href);

const ev = (lines) => ['BEGIN:VEVENT', ...lines, 'END:VEVENT'];
const ics = (...events) => ['BEGIN:VCALENDAR', ...events.flat(), 'END:VCALENDAR', ''].join('\r\n');
const cases = [
  ['daily on set days until a date', ics(ev(['UID:a', 'SUMMARY:Walk', 'DTSTART:20261130T070000Z', 'DTEND:20261130T073000Z', 'RRULE:FREQ=DAILY;BYDAY=MO,WE,FR;UNTIL=20261211']))],
  ['daily every third day, five times', ics(ev(['UID:a', 'SUMMARY:Water the plants', 'DTSTART:20261201T080000Z', 'RRULE:FREQ=DAILY;INTERVAL=3;COUNT=5']))],
  ['weekly every other week with an all-day skip', ics(ev(['UID:a', 'SUMMARY:Choir', 'DTSTART:20261102T190000Z', 'DURATION:PT2H', 'RRULE:FREQ=WEEKLY;INTERVAL=2', 'EXDATE;VALUE=DATE:20261214']))],
  ['monthly on the last Friday and the second Tuesday', ics(ev(['UID:a', 'SUMMARY:Book club', 'DTSTART:20261009T180000Z', 'RRULE:FREQ=MONTHLY;BYDAY=-1FR,2TU']))],
  ['monthly on the 31st, the 15th and the last day', ics(ev(['UID:a', 'SUMMARY:Bills', 'DTSTART:20261031T090000Z', 'RRULE:FREQ=MONTHLY;BYMONTHDAY=31']), ev(['UID:b', 'SUMMARY:Pay', 'DTSTART:20261015T090000Z', 'RRULE:FREQ=MONTHLY;BYMONTHDAY=15,-1']))],
  ['yearly on the 29th of February', ics(ev(['UID:a', 'SUMMARY:Leap day party', 'DTSTART;VALUE=DATE:20240229', 'RRULE:FREQ=YEARLY']))],
  ['durations, long and backwards', ics(ev(['UID:a', 'SUMMARY:Away', 'DTSTART:20261201T000000Z', 'DURATION:P1W2D']), ev(['UID:b', 'SUMMARY:Backwards', 'DTSTART:20261202T100000Z', 'DURATION:-PT1H']), ev(['UID:c', 'SUMMARY:Ends first', 'DTSTART:20261203T100000Z', 'DTEND:20261203T090000Z']))],
  ['all-day events, one day and three', ics(ev(['UID:a', 'SUMMARY:Holiday', 'DTSTART;VALUE=DATE:20261225']), ev(['UID:b', 'SUMMARY:Trip', 'DTSTART;VALUE=DATE:20261222', 'DTEND;VALUE=DATE:20261225']))],
  ['a moved one with no UID', ics(ev(['SUMMARY:Lesson', 'DTSTART:20261201T150000Z', 'RRULE:FREQ=WEEKLY;COUNT=3']), ev(['SUMMARY:Lesson (later)', 'RECURRENCE-ID:20261208T150000Z', 'DTSTART:20261208T170000Z']))],
  ['lower case, zones by name, quoted and Windows', ics(['begin:vevent', 'uid:a', 'summary:Quiet', 'dtstart;tzid=utc:20261201T120000', 'end:vevent'], ev(['UID:b', 'SUMMARY:Call', 'DTSTART;TZID="Etc/UTC":20261201T130000']), ev(['UID:c', 'SUMMARY:Outlook', 'DTSTART;TZID=UTC:20261201T140000']))],
  ['a frequency that is not worked out', ics(ev(['UID:a', 'SUMMARY:Hourly', 'DTSTART:20261201T100000Z', 'RRULE:FREQ=HOURLY;COUNT=5']))],
  ['an end before the start, and a count spent on skips', ics(ev(['UID:a', 'SUMMARY:Never', 'DTSTART:20261201T100000Z', 'RRULE:FREQ=DAILY;UNTIL=20261130T000000Z']), ev(['UID:b', 'SUMMARY:Thrice', 'DTSTART:20261201T110000Z', 'RRULE:FREQ=DAILY;COUNT=3', 'EXDATE:20261201T110000Z,20261202T110000Z']))],
  ['one that began before the span', ics(ev(['UID:a', 'SUMMARY:Overnight', 'DTSTART:20261130T220000Z', 'DTEND:20261201T020000Z']), ev(['UID:b', 'SUMMARY:Done before', 'DTSTART:20261130T200000Z', 'DTEND:20261201T000000Z']))],
  ['every day for two years: the first 300', ics(ev(['UID:a', 'SUMMARY:Pills', 'DTSTART:20260101T080000Z', 'RRULE:FREQ=DAILY']), ev(['UID:b', 'SUMMARY:Stretch', 'DTSTART:20260101T070000Z', 'RRULE:FREQ=DAILY;INTERVAL=2']))],
  ['values that do not read', ics(ev(['UID:a', 'SUMMARY:Bad start', 'DTSTART:2026-12-01']), ev(['UID:b', 'SUMMARY:Bad end', 'DTSTART:20261201T090000Z', 'DTEND:soon']), ev(['UID:c', 'DTSTART:20261201T100000Z']))],
  ['escapes, folds, alarms and a stray return', ics(ev(['UID:a', 'SUMMARY:Line\\none\\Ntwo\\\\n\\;\\,', 'LOCATION:Room', '\t4', 'BEGIN:VALARM', 'SUMMARY:Not this', 'BEGIN:X', 'END:X', 'END:VALARM', 'DTSTART:20261201T090000Z']), ev(['UID:b', 'SUMMARY:A\rB', 'DTSTART:20261201T100000Z']), ev(['UID:c', 'STATUS:cancelled', 'SUMMARY:Off', 'DTSTART:20261201T110000Z']))],
  ['a month day far below the month', ics(ev(['UID:a', 'SUMMARY:Far back', 'DTSTART:20261201T080000Z', 'RRULE:FREQ=MONTHLY;BYMONTHDAY=-40']))],
  ['a Sunday-start week and a year step', ics(ev(['UID:a', 'SUMMARY:Sundays', 'DTSTART:20261206T100000Z', 'RRULE:FREQ=WEEKLY;BYDAY=SU,SA,SU;COUNT=5']), ev(['UID:b', 'SUMMARY:Every other year', 'DTSTART:20241201T100000Z', 'RRULE:FREQ=YEARLY;INTERVAL=2']))],
];
const spans = { 'every day for two years: the first 300': ['2026-01-01', 800], 'yearly on the 29th of February': ['2027-01-01', 1200], 'monthly on the 31st, the 15th and the last day': ['2026-10-01', 150], 'monthly on the last Friday and the second Tuesday': ['2026-10-01', 120], 'a Sunday-start week and a year step': ['2026-12-01', 40], 'weekly every other week with an all-day skip': ['2026-11-01', 60], 'all-day events, one day and three': ['2026-12-20', 10] };
const DAY = 86400000;
const out = cases.map(([name, text]) => {
  const [first, days] = spans[name] || ['2026-12-01', 21];
  const from = Date.parse(`${first}T00:00:00Z`), to = from + days * DAY;
  try {
    const list = cal.eventsBetween([{ name: 'Home', events: cal.parseIcs(text) }], from, to, 'UTC');
    return { name, ics: text, from, to, count: list.length, said: cal.sayEvents(list, 'UTC') };
  } catch (e) {
    return { name, ics: text, from, to, error: e.message };
  }
});
process.stdout.write(`${JSON.stringify(out, null, 1)}\n`);
