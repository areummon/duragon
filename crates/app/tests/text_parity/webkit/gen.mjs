// Builds measure.html from ../corpus.json with the app's bundled fonts. Run it with run.js (see README.md).
// It records, per paragraph, WebKit's wrap points and line tops with the body's -0.004em letter-spacing, and the
// line tops of a code block (13.5px at 1.6, 21.6px lines).
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, '../../../../..');
const corpus = JSON.parse(readFileSync(resolve(here, '../corpus.json'), 'utf8'));
const fonts = resolve(repo, 'crates/app/assets/fonts/static');
const face = (family, file) => `@font-face{font-family:"${family}";src:url("file://${fonts}/${file}.ttf")}`;
const code = Array.from({ length: 37 }, (_, i) => `    for (int i${i} = 0; i${i} < n; i${i}++) { sum += seq[i${i}]; }`).join('\n');
const html = `<!doctype html><html><head><meta charset="utf-8">
<style>${face('Alegreya', 'alegreya-400-normal')}${face('Courier Prime', 'courier-prime-400-normal')}
body{margin:0;font-family:Alegreya;font-size:16px;line-height:1.8;letter-spacing:-0.004em}
code{font:inherit}
pre{margin:0;padding:0;font-family:"Courier Prime";font-size:13.5px;line-height:1.6;letter-spacing:0}
.ProseMirror{width:690px;white-space:pre-wrap} .ProseMirror p{margin:0}</style></head><body>
<div class="ProseMirror" id="a"></div>
<div class="ProseMirror"><div><pre id="pre"><code id="code"></code></pre></div></div>
<script>
const paras = ${JSON.stringify(corpus)};
const code = ${JSON.stringify(code)};
function lines(p) {
  const node = p.firstChild; const r = document.createRange(); const breaks = []; const tops = []; const base = p.getBoundingClientRect().top;
  for (let i = 0; i < node.length; i++) {
    r.setStart(node, i); r.setEnd(node, i + 1);
    const rect = r.getClientRects()[0]; if (!rect) continue;
    if (tops.length === 0 || rect.top > tops[tops.length - 1] + 2) { if (tops.length) breaks.push(i); tops.push(rect.top); }
  }
  return { breaks, tops: tops.map((t) => t - base), height: p.getBoundingClientRect().height };
}
Promise.all([document.fonts.load('16px Alegreya'), document.fonts.load('13.5px "Courier Prime"')]).then(() => document.fonts.ready).then(() => {
  const res = { paragraphs: [] };
  for (const e of paras) {
    const p = document.createElement('p'); p.textContent = e.t; document.getElementById('a').append(p);
    res.paragraphs.push({ set: e.set, t: e.t, ...lines(p) }); p.remove();
  }
  const c = document.getElementById('code'); c.textContent = code;
  const pre = document.getElementById('pre'); const cs = getComputedStyle(pre);
  const r = document.createRange(); const n = c.firstChild; const tops = []; const base = c.getBoundingClientRect().top;
  for (let i = 0; i < n.length; i++) {
    if (i > 0 && code[i - 1] !== '\\n') continue;
    r.setStart(n, i); r.setEnd(n, i + 1); const rect = r.getClientRects()[0]; if (rect) tops.push(rect.top - base);
  }
  res.code = { fontSize: cs.fontSize, lineHeight: cs.lineHeight, lineTops: tops, height: pre.getBoundingClientRect().height - parseFloat(cs.paddingTop) - parseFloat(cs.paddingBottom), lines: code.split('\\n').length };
  window.__result = res;
});
</script></body></html>`;
writeFileSync(resolve(here, 'measure.html'), html);
