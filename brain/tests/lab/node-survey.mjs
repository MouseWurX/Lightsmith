// Runs Bob's own lesson-builder survey on test files, for tests/lab_survey.rs.
//
//   node node-survey.mjs <bob app folder> <cases.json> <out.json>
//
// cases.json is { home, soffice, python, cases: [{ name, office, build }] } (written by lab_survey.rs, the files
// already made). Each case runs lab-lesson-jobs.js surveyBuild with HOME set to `home` (so the user folder name is
// the test's) and, when `office` is true, LibreOffice found at `soffice` with `python` as its Python (a fake that
// answers as office-uno.py would). The answers are written as JSON, by case name.
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const [app, casesFile, outFile] = process.argv.slice(2);
const spec = JSON.parse(fs.readFileSync(casesFile, 'utf8'));
process.env.HOME = spec.home;
process.env.USERPROFILE = spec.home;
const load = (rel) => import(pathToFileURL(path.join(app, rel)).href);
await load('src/lab.js'); // first, as Bob loads it: lab-lesson-jobs.js and lab.js import each other
const { lessonJobs } = await load('src/lab-lesson-jobs.js');

const office = { soffice: spec.soffice, python: spec.python, name: 'LibreOffice', version: '', where: 'set', dir: path.dirname(spec.soffice) };
const out = {};
for (const c of spec.cases) {
  const lab = { cfg: { agentDir: spec.agentDir }, officeFor: () => (c.office ? office : null) };
  try {
    out[c.name] = await lessonJobs.surveyBuild.call(lab, c.build);
  } catch (e) {
    out[c.name] = { error: e.message };
  }
}
fs.writeFileSync(outFile, JSON.stringify(out, null, 1));
process.exit(0);
