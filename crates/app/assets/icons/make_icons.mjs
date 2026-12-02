#!/usr/bin/env node
// Extracts the Lucide icons Duragon uses from node_modules/lucide-svelte into
// static SVG files with each icon's primary spec stroke-width baked in.
//
// Usage:
//   node make_icons.mjs <path-to-node_modules/lucide-svelte> [out-dir]
//
// Example (from crates/app/assets/icons):
//   node make_icons.mjs ../../../../../node_modules/lucide-svelte .

import fs from 'node:fs';
import path from 'node:path';

// [slug, defaultStrokeWidth] — every Lucide icon imported in src/ (plus copy.ts).
// Aliases in lucide-svelte (circle-help -> circle-question-mark, sliders -> sliders-vertical)
// are resolved through dist/icons/<slug>.js. `more-horizontal` is an alias for `ellipsis`.
const ICONS = [
  ['arrow-up', '1.8'],
  ['bold', '1.5'],
  ['check', '1.6'],
  ['chevron-down', '1.7'],
  ['chevron-left', '1.6'],
  ['chevron-right', '1.6'],
  ['chevron-up', '1.6'],
  ['circle-help', '1.6'],
  ['code', '1.5'],
  ['copy', '1.5'],
  ['download', '1.5'],
  ['ellipsis', '1.6'],
  ['external-link', '1.7'],
  ['eye-off', '1.5'],
  ['file-text', '1.5'],
  ['folder', '1.5'],
  ['folder-output', '1.5'],
  ['folder-plus', '1.5'],
  ['globe', '1.5'],
  ['heading-1', '1.5'],
  ['heading-2', '1.5'],
  ['heading-3', '1.5'],
  ['heading-4', '1.5'],
  ['history', '1.5'],
  ['italic', '1.5'],
  ['key-round', '1.5'],
  ['keyboard', '1.6'],
  ['library', '1.5'],
  ['lightbulb', '1.5'],
  ['list', '1.5'],
  ['list-ordered', '1.5'],
  ['maximize-2', '1.6'],
  ['menu', '1.6'],
  ['message-circle', '1.5'],
  ['minus', '1.5'],
  ['palette', '1.6'],
  ['pause', '1.8'],
  ['pencil', '1.5'],
  ['pin', '1.5'],
  ['play', '1.8'],
  ['plus', '1.5'],
  ['quote', '1.5'],
  ['rotate-ccw', '1.6'],
  ['search', '1.5'],
  ['send', '1.6'],
  ['settings', '1.5'],
  ['share', '1.5'],
  ['sliders', '1.5'],
  ['sliders-horizontal', '1.6'],
  ['square-code', '1.5'],
  ['strikethrough', '1.5'],
  ['text-quote', '1.5'],
  ['trash-2', '1.5'],
  ['type', '1.5'],
  ['underline', '1.5'],
  ['upload', '1.5'],
  ['user', '1.6'],
  ['users', '1.5'],
  ['volume-2', '1.5'],
  ['x', '1.5'],
];

const pkgDir = process.argv[2];
const outDir = process.argv[3] ?? '.';
if (!pkgDir) {
  console.error('usage: node make_icons.mjs <path-to-node_modules/lucide-svelte> [out-dir]');
  process.exit(2);
}

const iconsSrc = path.join(pkgDir, 'dist', 'icons');
const svgOut = path.join(outDir, 'lucide');
fs.mkdirSync(svgOut, { recursive: true });

function escapeAttr(val) {
  return String(val)
    .replaceAll('&', '&amp;')
    .replaceAll('"', '&quot;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;');
}

function renderSvg(nodes, strokeWidth) {
  const children = nodes
    .map(([tag, attrs]) => {
      const pairs = Object.entries(attrs)
        .map(([k, v]) => `${k}="${escapeAttr(v)}"`)
        .join(' ');
      return `  <${tag} ${pairs} />`;
    })
    .join('\n');
  return [
    `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="${strokeWidth}" stroke-linecap="round" stroke-linejoin="round">`,
    children,
    '</svg>',
    '',
  ].join('\n');
}

for (const [slug, strokeWidth] of ICONS) {
  const jsPath = path.join(iconsSrc, `${slug}.js`);
  const js = fs.readFileSync(jsPath, 'utf8');
  const targetMatch = js.match(/from "\.\/([^"]+\.svelte)"/);
  if (!targetMatch) {
    throw new Error(`could not resolve svelte target in ${jsPath}`);
  }
  const sveltePath = path.join(iconsSrc, targetMatch[1]);
  const svelte = fs.readFileSync(sveltePath, 'utf8');
  const nodeMatch = svelte.match(/const iconNode = (\[[\s\S]*?\]);/);
  if (!nodeMatch) {
    throw new Error(`could not extract iconNode from ${sveltePath}`);
  }
  const nodes = JSON.parse(nodeMatch[1]);
  const svg = renderSvg(nodes, strokeWidth);
  fs.writeFileSync(path.join(svgOut, `${slug}.svg`), svg, 'utf8');
}

fs.copyFileSync(path.join(pkgDir, 'LICENSE'), path.join(outDir, 'LICENSE'));
console.log(`wrote ${ICONS.length} SVGs to ${svgOut} and copied LICENSE`);
