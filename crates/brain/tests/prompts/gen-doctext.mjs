// Bob's answers on the words in documents (doc-text.js), for src/agent/doc_text.rs's test.
//   node crates/brain/tests/prompts/gen-doctext.mjs <bob app folder> > crates/brain/tests/golden/doctext.json
// Every case is a made-up document: the ones Bob's own test builds (test/run-desk-tools-test.js), more made here for
// the corners of his reader (entities, ASCII85, object streams, width tables, RTF Unicode, zip bombs, the 2,000,000
// character cap), and the LibreOffice-made files in crates/brain/tests/golden/docs, made from the made-up minutes.fodt,
// tally.fods and talk.fodp there (soffice --headless --convert-to docx|odt|rtf|pdf|epub minutes.fodt,
// xlsx|ods|pdf tally.fods, pptx|odp|pdf talk.fodp; the sources themselves are cases too). Each answer is Bob's own docTextFrom (and pdfPages for a PDF), called as his tools call them. The Rust port
// must give the same answer, or the same error, for every one.
import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';
import { pathToFileURL, fileURLToPath } from 'node:url';

const app = process.argv[2];
if (!app) { console.error('usage: gen-doctext.mjs <bob app folder>'); process.exit(2); }
const dt = await import(pathToFileURL(path.join(app, 'src', 'doc-text.js')).href);
const here = path.dirname(fileURLToPath(import.meta.url));
const docsDir = path.join(here, '..', 'golden', 'docs');

// ---------- a zip in memory (stored or deflated; sizes can be told wrong on purpose)
function zip(entries, { method = 8 } = {}) {
  const parts = [], central = [];
  let off = 0;
  for (const e of entries) {
    const name = Buffer.from(e.name, 'utf8');
    const raw = Buffer.isBuffer(e.data) ? e.data : Buffer.from(e.data, 'utf8');
    const m = e.method ?? method;
    const data = e.packed ?? (m === 8 ? zlib.deflateRawSync(raw) : raw);
    const size = e.size ?? raw.length;
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0); local.writeUInt16LE(20, 4); local.writeUInt16LE(m, 8);
    local.writeUInt32LE(data.length, 18); local.writeUInt32LE(size, 22); local.writeUInt16LE(name.length, 26);
    const at = off;
    parts.push(local, name, data); off += 30 + name.length + data.length;
    const c = Buffer.alloc(46);
    c.writeUInt32LE(0x02014b50, 0); c.writeUInt16LE(20, 4); c.writeUInt16LE(20, 6); c.writeUInt16LE(m, 10);
    c.writeUInt32LE(data.length, 20); c.writeUInt32LE(size, 24); c.writeUInt16LE(name.length, 28); c.writeUInt32LE(at, 42);
    central.push(Buffer.concat([c, name]));
  }
  const cd = Buffer.concat(central);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0); end.writeUInt16LE(entries.length, 8); end.writeUInt16LE(entries.length, 10);
  end.writeUInt32LE(cd.length, 12); end.writeUInt32LE(off, 16);
  return Buffer.concat([...parts, cd, end]);
}
const z = (o, opts) => zip(Object.entries(o).map(([name, data]) => ({ name, data })), opts);
const L = (s) => Buffer.from(s, 'latin1');

// ---------- Bob's own test documents (run-desk-tools-test.js)
const W = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"';
const cases = [];
const add = (name, ext, data) => cases.push({ name, ext, data });
add('bob-docx', 'docx', z({
  '[Content_Types].xml': '<Types/>',
  'word/document.xml': `<w:document ${W}><w:body><w:p><w:r><w:t>Pets &amp; animals</w:t></w:r></w:p><w:p><w:r><w:t xml:space="preserve">Cats are </w:t></w:r><w:r><w:t>allowed.</w:t></w:r><w:r><w:delText>Dogs too.</w:delText></w:r></w:p>`
    + '<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Rent</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>900</w:t></w:r></w:p><w:p><w:r><w:t>a month</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>'
}));
add('bob-xlsx', 'xlsx', z({
  'xl/workbook.xml': '<workbook><sheets><sheet name="Money" sheetId="1"/><sheet name="Notes &amp; more" sheetId="2"/></sheets></workbook>',
  'xl/sharedStrings.xml': '<sst><si><t>Wings</t></si><si><r><t>Dragon </t></r><r><t>fuel</t></r></si></sst>',
  'xl/worksheets/sheet1.xml': '<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1"><v>42.5</v></c></row><row r="2"><c r="C2" t="s"><v>1</v></c><c r="D2" t="b"><v>1</v></c></row></sheetData></worksheet>',
  'xl/worksheets/sheet2.xml': '<worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>inline words</t></is></c></row></sheetData></worksheet>'
}));
add('bob-pptx', 'pptx', z({
  'ppt/slides/slide10.xml': '<p:sld><a:p><a:r><a:t>Ten</a:t></a:r></a:p></p:sld>',
  'ppt/slides/slide2.xml': '<p:sld><a:p><a:r><a:t>Two</a:t></a:r></a:p><a:p><a:r><a:t>second line</a:t></a:r></a:p></p:sld>',
  'ppt/notesSlides/notesSlide2.xml': '<p:notes><a:p><a:r><a:t>Say it slowly</a:t></a:r></a:p></p:notes>'
}));
add('bob-ods', 'ods', z({
  mimetype: 'application/vnd.oasis.opendocument.spreadsheet',
  'content.xml': '<office:document-content><table:table table:name="Tally"><table:table-row><table:table-cell><text:p>Apples</text:p></table:table-cell><table:table-cell table:number-columns-repeated="2"/><table:table-cell><text:p>7</text:p></table:table-cell></table:table-row></table:table></office:document-content>'
}));
add('bob-odp', 'odp', z({
  mimetype: 'application/vnd.oasis.opendocument.presentation',
  'content.xml': '<office:document-content><draw:page draw:name="p1"><text:p>Hello<text:s text:c="2"/>there</text:p><presentation:notes><draw:page-thumbnail/><text:p>Wave</text:p></presentation:notes></draw:page></office:document-content>'
}));
add('bob-epub', 'epub', z({
  'META-INF/container.xml': '<container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>',
  'OEBPS/content.opf': '<package><manifest><item id="c2" href="two.xhtml"/><item id="c1" href="one.xhtml"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>',
  'OEBPS/one.xhtml': '<html><head><title>skip me</title></head><body><h1>Chapter one</h1><p>It was a dark night.</p></body></html>',
  'OEBPS/two.xhtml': '<html><body><p>Chapter two begins.</p></body></html>'
}));
add('bob-rtf', 'rtf', L('{\\rtf1\\ansi{\\fonttbl{\\f0 Arial;}}{\\*\\generator Word;}\\f0 Dear Sam,\\par Caf\\\'e9 at \\u8364? 5\\par}'));

const cmap = (pairs) => `/CIDInit /ProcSet findresource begin\nbegincmap\n${pairs.length} beginbfchar\n${pairs.map(([c, u]) => `<${c}> <${u}>`).join('\n')}\nendbfchar\nendcmap`;
const stream = (dict, body, flate = false) => { const data = flate ? zlib.deflateSync(Buffer.from(body, 'latin1')) : Buffer.from(body, 'latin1'); return Buffer.concat([L(`<< ${dict}${flate ? ' /Filter /FlateDecode' : ''} /Length ${data.length} >>\nstream\n`), data, L('\nendstream')]); };
const page = 'BT /F1 12 Tf 72 720 Td <00010002> Tj ET\nBT /F2 12 Tf 72 700 Td [<0001> -300 <0002>] TJ ET\nBT /F1 12 Tf 0 -20 Td (plain words here) Tj T* (next line) Tj ET';
function makePdf({ objStm = false } = {}) {
  const parts = [L('%PDF-1.5\n')];
  const obj = (n, body) => parts.push(L(`${n} 0 obj\n`), Buffer.isBuffer(body) ? body : L(body), L('\nendobj\n'));
  obj(1, '<< /Type /Catalog /Pages 2 0 R >>');
  obj(2, '<< /Type /Pages /Kids [3 0 R] /Count 1 >>');
  obj(3, '<< /Type /Page /Parent 2 0 R /Resources << /Font << /F1 5 0 R /F2 6 0 R >> >> /Contents 4 0 R >>');
  obj(4, stream('', page, true));
  const f5 = '<< /Type /Font /Subtype /Type0 /BaseFont /A /ToUnicode 7 0 R >>', f6 = '<< /Type /Font /Subtype /Type0 /BaseFont /B /ToUnicode 8 0 R >>';
  if (objStm) {
    const head = `5 0 6 ${f5.length + 1} `;
    obj(9, stream(`/Type /ObjStm /N 2 /First ${head.length}`, `${head}${f5}\n${f6}`, true));
  } else { obj(5, f5); obj(6, f6); }
  obj(7, stream('', cmap([['0001', '0048'], ['0002', '0069']]), true));
  obj(8, stream('', cmap([['0001', '004F'], ['0002', '004B']]), true));
  parts.push(L('trailer\n<< /Root 1 0 R >>\n%%EOF\n'));
  return Buffer.concat(parts);
}
add('bob-pdf', 'pdf', makePdf());
add('bob-pdf-objstm', 'pdf', makePdf({ objStm: true }));
add('bob-scan', 'pdf', L('%PDF-1.4\n1 0 obj << /Type /XObject /Subtype /Image /Length 3 >>\nstream\nabc\nendstream\nendobj\n%%EOF'));
add('bob-dummy', 'pdf', L('%PDF-1.4\n1 0 obj << /Length 44 >>\nstream\nBT /F1 12 Tf 72 712 Td (Dummy PDF file) Tj ET\nendstream\nendobj\n%%EOF'));
const widths = Array.from({ length: 95 }, (_, i) => (i + 32 === 109 ? 833 : i === 0 ? 250 : 500)).join(' ');
const pieceBody = 'BT /F1 1 Tf 18 0 0 18 56.8 721.4 Tm (Dumm) Tj 2.666 0 Td (y) Tj 0.75 0 Td (PDF) Tj 1.75 0 Td (fi) Tj 1 0 Td (le) Tj ET';
add('bob-pieces', 'pdf', L(`%PDF-1.4\n1 0 obj << /Length ${pieceBody.length} >>\nstream\n${pieceBody}\nendstream\nendobj\n2 0 obj << /Type /Font /Subtype /TrueType /BaseFont /Arial /FirstChar 32 /LastChar 126 /Widths [${widths}] >>\nendobj\n3 0 obj << /Type /Page /Resources << /Font << /F1 2 0 R >> >> /Contents 1 0 R >>\nendobj\n%%EOF`));
const kern = 'BT /F1 12 Tf 72 712 Td [(Dumm) 20 (y) -250 (PDF) -250 (fi) 15 (le)] TJ ET';
add('bob-kerned', 'pdf', L(`%PDF-1.4\n1 0 obj << /Length ${kern.length} >>\nstream\n${kern}\nendstream\nendobj\n2 0 obj << /Type /Font /Subtype /TrueType /FirstChar 32 /Widths [${widths}] >>\nendobj\n3 0 obj << /Type /Page /Resources << /Font << /F1 2 0 R >> >> >>\nendobj\n%%EOF`));
const far = 'BT /F2 10 Tf 72 712 Td (Two) Tj 40 0 Td (words) Tj 45 0 Td (apart) Tj ET';
add('bob-nofont', 'pdf', L(`%PDF-1.4\n1 0 obj << /Length ${far.length} >>\nstream\n${far}\nendstream\nendobj\n%%EOF`));
const even = Array.from({ length: 95 }, () => 500).join(' ');
const cite = 'BT /F1 10 Tf 72 700 Td (Attention [) Tj ET BT /F1 10 Tf 127 700 Td (13) Tj ET BT /F1 10 Tf 137 700 Td (]) Tj 0 3.5 Td (2) Tj 0 -3.5 Td ( is all) Tj ET BT /F1 10 Tf 72 688 Td (next line) Tj ET BT /F1 1 Tf 10 0 0 10 72 676 Tm (by) Tj ET BT /F1 1 Tf 10 0 0 10 90 676 Tm (Tm) Tj ET';
add('bob-cite', 'pdf', L(`%PDF-1.4\n1 0 obj << /Length ${cite.length} >>\nstream\n${cite}\nendstream\nendobj\n2 0 obj << /Type /Font /Subtype /TrueType /FirstChar 32 /LastChar 126 /Widths [${even}] >>\nendobj\n3 0 obj << /Type /Page /Resources << /Font << /F1 2 0 R >> >> /Contents 1 0 R >>\nendobj\n%%EOF`));
const pg = (s, y = 712) => `BT /F1 12 Tf 72 ${y} Td (${s}) Tj ET`;
const st = (n, s) => `${n} 0 obj << /Length ${s.length} >>\nstream\n${s}\nendstream\nendobj\n`;
add('bob-updated', 'pdf', L('%PDF-1.5\n1 0 obj << /Type /Catalog /Pages 2 0 R >>\nendobj\n2 0 obj << /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>\nendobj\n'
  + '4 0 obj << /Type /Page /Parent 2 0 R /Contents 6 0 R >>\nendobj\n' + st(6, pg('Page two words')) + '3 0 obj << /Type /Page /Parent 2 0 R /Contents 5 0 R >>\nendobj\n' + st(5, pg('An old copy of page one'))
  + 'trailer << /Root 1 0 R >>\n%%EOF\n' + st(5, pg('Attention Is All You Need')) + '1 0 obj << /Type /Catalog /Pages 2 0 R >>\nendobj\ntrailer << /Root 1 0 R /Prev 9 >>\n%%EOF\n'));
add('bob-tree', 'pdf', L('%PDF-1.5\n1 0 obj << /Type /Catalog /Pages 2 0 R >>\nendobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n3 0 obj << /Type /Page /Parent 2 0 R /Contents [5 0 R 6 0 R] >>\nendobj\n' + st(6, pg('second half', 698)) + st(5, pg('First half')) + '%%EOF\n'));
add('bob-old-doc', 'doc', L('x'));
add('bob-broken-zip', 'docx', L('not a zip at all, sorry, not one bit'));
add('bob-bomb', 'docx', zip([{ name: 'word/document.xml', data: Buffer.alloc(20 * 1024 * 1024, 32) }]));

// ---------- more corners
add('words-entities', 'docx', z({ 'word/document.xml': '<w:document><w:body><w:p><w:t>&AMP; &lt;b&gt; &#65;&#x42;&#X43; &#0; &#1114112; &#xD83D;&#xDE00; &#128512; &nope; &constructor; &nbsp;x&apos;s &quot;q&quot;</w:t></w:p>'
  + '<w:p><w:r><w:t>tab</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>bed</w:t><w:br w:type="page"/><w:t>after break</w:t><w:cr/><w:t>cr</w:t></w:r></w:p>'
  + '<w:p><w:r><w:t>   lots    of     spaces   </w:t></w:r></w:p><w:p></w:p><w:p></w:p><w:p></w:p><w:p><w:t>after blanks</w:t></w:p>'
  + '<w:tbl><w:tr><w:tc><w:tcPr><w:tcW w:w="10"/></w:tcPr><w:p><w:t>A</w:t></w:p></w:tc><w:tc><w:p><w:t></w:t></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:t>B</w:t></w:p></w:tc></w:tr></w:tbl></w:body></w:document>',
  'word/footnotes.xml': '<w:footnotes><w:footnote><w:p><w:t>A note at the foot.</w:t></w:p></w:footnote></w:footnotes>',
  'word/endnotes.xml': '<w:endnotes><w:endnote><w:p><w:t>  </w:t></w:p></w:endnote></w:endnotes>' }));
add('word-bom-stored', 'docm', z({ 'word/document.xml': '﻿<?xml version="1.0"?><w:document><w:p><w:t>Kept as stored</w:t></w:p></w:document>' }, { method: 0 }));
add('word-no-body', 'dotx', z({ 'word/other.xml': '<x/>' }));
add('xlsx-corners', 'xlsm', z({
  'xl/workbook.xml': '<workbook><sheets><sheet name="First" sheetId="1"/></sheets></workbook>',
  'xl/sharedStrings.xml': '<sst><si><t>zero</t></si><si><t>one</t><rPh sb="0"><t>reading</t></rPh></si><si><t>  spaced\n out  </t></si></sst>',
  'xl/worksheets/sheet2.xml': '<worksheet><sheetData><row r="1"><c r="B1" t="s"><v></v></c><c r="C1" t="s"><v>1.0</v></c><c r="D1" t="s"><v>1.5</v></c><c r="E1" t="s"><v> 2 </v></c><c t="b"><v>0</v></c><c r="AA1"><v>&lt;5</v></c></row><row r="2"><c r="A2"/><c r="B2" t="str"><v>x</v></c></row><row r="3"><c r="A3" t="s"><v>9</v></c></row></sheetData></worksheet>',
  'xl/worksheets/sheet10.xml': '<worksheet><sheetData></sheetData></worksheet>',
  'xl/worksheets/sheet1.xml': '<worksheet><sheetData><row><c><v>1</v></c><c><v>2</v></c></row></sheetData></worksheet>'
}));
add('xlsx-no-sheets', 'xlsx', z({ 'xl/workbook.xml': '<workbook/>' }));
add('pptx-notes', 'ppsx', z({
  'ppt/slides/slide1.xml': '<p:sld><a:p><a:r><a:t>Line</a:t></a:r><a:br/><a:r><a:t>break</a:t></a:r><a:tab/><a:r><a:t>tab</a:t></a:r></a:p></p:sld>',
  'ppt/notesSlides/notesSlide1.xml': '<p:notes><a:p><a:t>12</a:t></a:p><a:p><a:t>Real note</a:t></a:p><a:p><a:t> 3 </a:t></a:p></p:notes>',
  'ppt/slides/slide3.xml': '<p:sld/>',
  'ppt/notesSlides/notesSlide3.xml': '<p:notes><a:p><a:t>7</a:t></a:p></p:notes>'
}));
add('pptx-none', 'pptx', z({ 'ppt/presentation.xml': '<p/>' }));
add('odt-corners', 'odt', z({
  mimetype: 'application/vnd.oasis.opendocument.text',
  'content.xml': '<office:document-content><text:h>Title &amp; more</text:h><text:p>Page <text:page-number>3</text:page-number> here<text:tab/>tabbed<text:line-break/>broken<text:s/>one<text:s text:c="99"/>many</text:p>'
    + '<table:table table:name="T1"><table:table-row><table:table-cell><text:p>a</text:p><text:p>b</text:p></table:table-cell><table:table-cell/><table:table-cell table:number-columns-repeated="120"/></table:table-row></table:table>'
    + '<draw:page-thumbnail/><draw:page>x</draw:page></office:document-content>'
}));
add('odt-empty', 'odt', z({ mimetype: 'application/vnd.oasis.opendocument.text' }));
add('epub-escaped', 'epub', z({
  'META-INF/container.xml': '<container><rootfile full-path="content.opf"/></container>',
  'content.opf': '<package><item id="a" href="ch%201.html"/><item id="b" href="sub/../two.htm"/><spine><itemref idref="b"/><itemref idref="a"/><itemref idref="missing"/></spine></package>',
  'ch 1.html': '<HTML><BODY><P>One<BR>more<HR>line</P><TABLE><TR><TD><p>cell</p> a</TD><TH>head</TH></TR></TABLE><SCRIPT>var x;</SCRIPT><Style>p{}</sTyle></BODY></HTML>',
  'two.htm': '<body><noscript>hidden</noscript><div>Two &amp; &#x41; &hellip; done</div><script>never closed'
}));
add('epub-bad-uri', 'epub', z({
  'META-INF/container.xml': '<container><rootfile full-path="OPS/c.opf"/></container>',
  'OPS/c.opf': '<package><item id="a" href="bad%E0%A4%A.html"/><spine><itemref idref="a"/></spine></package>'
}));
add('epub-no-spine', 'epub', z({ 'b.xhtml': '<p>Bee</p>', 'a.html': '<p>Ay</p>', 'c.txt': 'no' }));
add('epub-empty', 'epub', z({ 'x.xhtml': '<p>   </p>' }));
add('rtf-corners', 'rtf', L('{\\rtf1\\ansi\\uc2{\\colortbl;\\red0;}{\\info{\\title T}}A\\tab B\\cell C\\row \\u-3913xxD\\uc0\\u233 e\\~f\\-g\\*h\\\\i\\{j\\}k\\\nl\\\'41\\\'zz\\averyveryverylongcontrolwordthatgoesonandonandon m\\line n{\\*\\x hidden}o\\sect p\\page q\r\nr\\u70000? s\\u}'));
add('rtf-not', 'rtf', L('plain text'));
add('rtf-latin1', 'rtf', Buffer.from([...L('  {\\rtf1 '), 0xe9, 0xa0, ...L('ok}')]));
add('new-ext', 'txt', L('words'));
add('bad-ext-case', '.PDF', makePdf());
add('big-docx', 'docx', z({ 'word/document.xml': `<w:document><w:p><w:t>${'lamp '.repeat(410000)}</w:t></w:p><w:p><w:t>end</w:t></w:p></w:document>` }));
add('zip-damaged', 'docx', zip([{ name: 'word/document.xml', data: 'x', packed: Buffer.from([0xff, 0xff, 0xff]), method: 8 }]));
add('zip-wrong-size', 'docx', zip([{ name: 'word/document.xml', data: '<w:p><w:t>short</w:t></w:p>', size: 3 }]));
add('zip-other-method', 'docx', zip([{ name: 'word/document.xml', data: 'x', method: 12 }]));
add('zip-dir-and-skip', 'docx', z({ 'word/': '', 'word/document.xml': '<w:p><w:t>dir skipped</w:t></w:p>', 'word/media/a.png': 'PNG' }));

// PDFs made by hand for the corners of the PDF reader.
const pdf = (objs, { head = '%PDF-1.4\n', tail = '%%EOF\n' } = {}) => Buffer.concat([L(head), ...objs.map(([n, body]) => Buffer.concat([L(`${n} 0 obj\n`), Buffer.isBuffer(body) ? body : L(body), L('\nendobj\n')])), L(tail)]);
const a85 = (buf) => { let s = ''; for (let i = 0; i < buf.length; i += 4) { const c = buf.subarray(i, i + 4); const n = Buffer.concat([c, Buffer.alloc(4 - c.length)]).readUInt32BE(0); if (n === 0 && c.length === 4) { s += 'z'; continue; } let d = []; let v = n; for (let k = 0; k < 5; k++) { d.unshift(String.fromCharCode(33 + (v % 85))); v = Math.floor(v / 85); } s += d.join('').slice(0, c.length + 1); } return s + '~>'; };
const textOps = 'BT /F1 12 Tf 72 700 Td (Ascii eighty-five \\(works\\) \\101\\102 \\\nnext) Tj ET';
add('pdf-a85', 'pdf', pdf([[1, Buffer.concat([L(`<< /Filter /ASCII85Decode /Length ${a85(L(textOps)).length} >>\nstream\n`), L(a85(L(textOps))), L('\nendstream')])]]));
const flated = zlib.deflateSync(L('BT /F1 12 Tf 72 700 Td (Both filters at once) Tj ET'));
add('pdf-a85-flate', 'pdf', pdf([[1, Buffer.concat([L(`<< /Filter [/ASCII85Decode /FlateDecode] /Length 999 >>\nstream\n`), L(a85(flated)), L('\nendstream')])]]));
add('pdf-lzw', 'pdf', pdf([[1, Buffer.concat([L('<< /Filter /LZWDecode /Length 40 >>\nstream\n'), L('BT (lzw words are skipped here) Tj ET'), L('\nendstream')])], [2, stream('', 'BT /F1 9 Tf 72 700 Td (The other stream) Tj ET')]]));
// Cut off: without its last 4 bytes (the check sum) every word is there; cut deeper, the words up to the cut.
const cut = zlib.deflateSync(L('BT /F1 12 Tf 72 700 Td ' + Array.from({ length: 60 }, (_, i) => `(word${i * 7919 % 1000}) Tj `).join('') + 'ET'));
for (const n of [4, 30]) add(`pdf-truncated-flate-${n}`, 'pdf', pdf([[1, Buffer.concat([L(`<< /Filter /FlateDecode /Length ${cut.length - n} >>\nstream\n`), cut.subarray(0, cut.length - n), L('\nendstream')])]]));
add('pdf-encrypted', 'pdf', L('%PDF-1.4\n1 0 obj << /Length 10 >>\nstream\nBT (x) Tj ET\nendstream\nendobj\ntrailer << /Encrypt 5 0 R >>\n%%EOF'));
add('pdf-not', 'pdf', L('hello, not a pdf'));
add('pdf-garble', 'pdf', pdf([[1, stream('', 'BT /F1 12 Tf 72 700 Td <0102030405060708090a0b0c0d0e0f1011121314> Tj ET')]]));
// A bfrange with a start code and one with a list; a Type0 font with a W array kept in its own object; quote operators.
const range = '/CIDInit begin\n2 beginbfrange\n<0010> <0013> <0041>\n<0020> <0022> [<0078> <00790079> <D83DDE00>]\nendbfrange\n1 beginbfchar\n<03> <0020>\nendbfchar\nendcmap';
const t0 = 'BT /T1_0 10 Tf 72 700 Td <0010001100120013> Tj <0003> Tj <00200021002200230024> Tj ET BT /T1_0 10 Tf 72 680 Td (quoted) \' 2 3 (dbl) " T* (star) Tj ET';
add('pdf-type0', 'pdf', pdf([
  [1, '<< /Type /Catalog /Pages 2 0 R >>'], [2, '<< /Type /Pages /Kids [3 0 R] >>'],
  [3, '<< /Type /Page /Resources 9 0 R /Contents [4 0 R] >>'], [9, '<< /Font 10 0 R >>'], [10, '<< /T1_0 5 0 R >>'],
  [4, stream('', t0, true)], [5, '<< /Type /Font /Subtype /Type0 /DescendantFonts 6 0 R /ToUnicode 7 0 R >>'],
  [6, '[11 0 R]'], [11, '<< /Type /Font /Subtype /CIDFontType2 /DW 600 /W 12 0 R >>'], [12, '[16 [500 500 500 500] 32 34 400 3 3 250]'],
  [7, stream('', range, true)]
]));
// Length given by reference (Node reads the first digit of it), a stream with a wrong Length, and Tm with too few numbers.
const body1 = 'BT /F9 11 Tf 1 0 0 1 100 500 Tm (Indirect length) Tj 0 0 Tm (and) Tj 5 Tm (few numbers) Tj ET';
add('pdf-length-ref', 'pdf', pdf([[1, Buffer.concat([L('<< /Length 20 0 R >>\nstream\n'), L(body1), L('\nendstream')])], [20, String(body1.length)],
  [2, Buffer.concat([L('<< /Length 3 >>\nstream\n'), L('BT (wrong length kept whole) Tj ET'), L('\nendstream')])]]));
add('pdf-dict-no-open', 'pdf', L('%PDF-1.4\n1 0 obj [1 2]\nstream\nBT (no dictionary at all) Tj ET\nendstream\nendobj\n%%EOF'));
add('pdf-few-letters', 'pdf', pdf([[1, stream('', 'BT /F1 12 Tf (@@@@ #### $$$$ %%%% ^^^^ ab) Tj ET')]]));
add('pdf-hex-odd', 'pdf', pdf([[1, stream('', 'BT /F1 12 Tf <48 65 6C 6C 6F 2> Tj ( W\\157rld) Tj ET')]]));
add('pdf-nested', 'pdf', pdf([[1, stream('', 'BT /F1 12 Tf (one (two) three) Tj [(far) -500 (apart) 100 (close)] TJ ET\nBT 1 0 0 1 300 0 Tm (block two) Tj ET BT 2 0 Td (same line) Tj ET')]]));
// Simple-font widths from FirstChar, MissingWidth, and a /Widths array in its own object.
add('pdf-widths', 'pdf', pdf([[1, '<< /Type /Page /Resources << /Font << /A 2 0 R /B 3 0 R >> >> /Contents 4 0 R >>'],
  [2, '<< /Type /Font /Subtype /Type1 /FirstChar 65 /Widths 5 0 R /MissingWidth 300 >>'], [5, '[600 600 600]'],
  [3, '<< /Type /Font /Subtype /Type1 /FirstChar 65 /Widths [400] >>'],
  [4, stream('', 'BT /A 10 Tf 72 700 Td (ABC) Tj 18 0 Td (ABZ) Tj 15 0 Td (end) Tj ET BT /B 10 Tf 72 680 Td (AA) Tj 8 0 Td (A) Tj 10 0 Td (B) Tj ET', true)]]));

// LibreOffice-made files (crates/brain/tests/golden/docs).
for (const f of fs.readdirSync(docsDir).filter((f) => !/^readme/i.test(f)).sort()) cases.push({ name: f, ext: path.extname(f).slice(1), file: f });

const out = [];
for (const c of cases) {
  const buf = c.file ? fs.readFileSync(path.join(docsDir, c.file)) : c.data;
  const row = { name: c.name, ext: c.ext };
  if (c.file) row.file = c.file; else row.data = buf.toString('base64');
  try { row.text = dt.docTextFrom(buf, c.ext); } catch (e) { row.error = e.message; row.docError = e instanceof dt.DocError; }
  if (String(c.ext).toLowerCase().replace(/^\./, '') === 'pdf') { try { row.pages = dt.pdfPages(buf); } catch (e) { row.pagesError = e.message; } }
  out.push(row);
}
const html = ['<script>x()</script><style>p{}</style><p>Hi&nbsp;there</p>', '<P>a</p >b<br/>c<td>d</td><th x="1">e<div>f</div></th>', '<head><title>t</title></HEAD>body', '<SCRIPT>a</script>b<script>c', '<td>open'];
const ents = ['&amp;&AMP;&Amp;', '&#65;&#x41;&#X41;&#xg;', '&constructor; &CONSTRUCTOR; &tostring;', '&#55357;&#56832;', '&#xFFFFFFFFFFFFFFFFFFFF;', '&#00000065;'];
process.stdout.write(JSON.stringify({ cases: out, html: html.map((h) => ({ html: h, text: dt.htmlText(h) })), entities: ents.map((e) => ({ text: e, out: dt.decodeEntities(e) })) }, null, 1) + '\n');
