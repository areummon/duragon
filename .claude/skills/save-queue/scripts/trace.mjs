#!/usr/bin/env node
// Reads everystate's -json result on stdin and prints the verdict and, for a failure, each step of the
// shortest trace with only the variables that changed. Usage: everystate -json ... | node trace.mjs
let raw = '';
process.stdin.on('data', (d) => (raw += d));
process.stdin.on('end', () => {
  const line = raw.trim().split('\n').filter((l) => l.startsWith('{')).pop();
  if (!line) {
    console.log(raw);
    process.exit(2);
  }
  const r = JSON.parse(line);
  console.log(`${r.status}${r.name ? ` ${r.name}` : ''}: ${r.distinct} distinct states, depth ${r.depth}`);
  let prev = {};
  (r.trace || []).forEach((s, i) => {
    const changed = Object.entries(s.state)
      .filter(([k, v]) => prev[k] !== v)
      .map(([k, v]) => `${k}=${v}`);
    console.log(`${i + 1}. ${s.action ?? 'Init'}  ${i === 0 ? '' : changed.join(' ')}`);
    prev = s.state;
  });
  if (r.message) console.log(r.message);
});
