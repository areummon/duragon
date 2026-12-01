// Regenerates easing.json: the golden vectors for crates/app/src/motion/ease.rs.
//   node crates/app/tests/golden/make_easing.mjs > crates/app/tests/golden/easing.json
// Two independent references per curve, sampled at t = 0, 1/40, ..., 1:
//   svelte: the Newton solver copied verbatim from src/lib/motion/transitions.ts (x tolerance 1e-5, slope guard).
//   css:    bisection on x to 2^-60, which is what a browser's cubic-bezier() is specified to compute.
const curves = {
  settle: [0, 0, 0.58, 1], tether: [0.3, 0.7, 0.3, 1], reply: [0.2, 0.7, 0.2, 1], ink: [0.25, 0.6, 0.3, 1],
  splat: [0.2, 0.9, 0.25, 1.12], step: [0.22, 1, 0.36, 1], theme: [0.77, 0, 0.175, 1], ui: [0.4, 0, 0.2, 1],
  drawer: [0.16, 1, 0.3, 1], in_out: [0.42, 0, 0.58, 1], in: [0.42, 0, 1, 1],
};

// --- verbatim from src/lib/motion/transitions.ts ---
function bezier(x1, y1, x2, y2) {
  const cx = 3 * x1, bx = 3 * (x2 - x1) - cx, ax = 1 - cx - bx;
  const cy = 3 * y1, by = 3 * (y2 - y1) - cy, ay = 1 - cy - by;
  const x = (s) => ((ax * s + bx) * s + cx) * s;
  const y = (s) => ((ay * s + by) * s + cy) * s;
  return (t) => {
    let s = t;
    for (let i = 0; i < 8; i++) {
      const err = x(s) - t;
      const d = (3 * ax * s + 2 * bx) * s + cx;
      if (Math.abs(err) < 1e-5 || Math.abs(d) < 1e-6) break;
      s -= err / d;
    }
    return y(Math.min(1, Math.max(0, s)));
  };
}
// --- end verbatim ---

function css(x1, y1, x2, y2) {
  const cx = 3 * x1, bx = 3 * (x2 - x1) - cx, ax = 1 - cx - bx;
  const cy = 3 * y1, by = 3 * (y2 - y1) - cy, ay = 1 - cy - by;
  return (t) => {
    let lo = 0, hi = 1;
    for (let i = 0; i < 60; i++) {
      const s = (lo + hi) / 2;
      if (((ax * s + bx) * s + cx) * s < t) lo = s; else hi = s;
    }
    const s = (lo + hi) / 2;
    return ((ay * s + by) * s + cy) * s;
  };
}
const quintOut = (t) => { t = t - 1; return t * t * t * t * t + 1; }; // svelte/easing

const ts = Array.from({ length: 41 }, (_, i) => i / 40);
const out = { t: ts, curves: {} };
for (const [name, p] of Object.entries(curves)) {
  const sv = bezier(...p), cs = css(...p);
  out.curves[name] = { points: p, svelte: ts.map(sv), css: ts.map(cs) };
}
out.curves.quint_out = { points: null, svelte: ts.map(quintOut), css: ts.map(quintOut) };
// The overshoot of ease-splat, sampled finely.
let peak = [0, 0];
for (let i = 0; i <= 10000; i++) { const t = i / 10000, v = css(...curves.splat)(t); if (v > peak[1]) peak = [t, v]; }
out.splat_peak = { t: peak[0], value: peak[1] };
console.log(JSON.stringify(out));
