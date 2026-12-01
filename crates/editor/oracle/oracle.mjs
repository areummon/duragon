// Tiptap oracle: runs scripted input sequences through the repo's real editor (src/lib/editor/create.ts, its own
// extensions and plugins) under happy-dom and writes the resulting JSON as fixtures for crates/editor/tests/oracle.rs.
//
//   node crates/editor/oracle/oracle.mjs            writes crates/editor/oracle/fixtures/*.json
//
// Positions are chosen on a textblock grid ([n-th textblock in reading order, offset]) and written out as absolute
// positions, so the Rust side replays exact positions. Every fixture is ASCII, so UTF-16 and UTF-8 positions agree.
import { Window } from 'happy-dom';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const win = new Window({ url: 'http://localhost/' });
for (const key of Object.getOwnPropertyNames(win)) {
  if (key in globalThis || key === 'undefined') continue;
  try {
    Object.defineProperty(globalThis, key, { configurable: true, get: () => win[key], set: (v) => Object.defineProperty(globalThis, key, { value: v, writable: true, configurable: true }) });
  } catch {}
}
for (const key of ['window', 'document', 'navigator', 'location']) {
  Object.defineProperty(globalThis, key, { configurable: true, writable: true, value: key === 'window' ? win : win[key] });
}

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, '../../..');
process.chdir(root);

globalThis.Option = function Option(text = '', value) {
  const o = win.document.createElement('option');
  o.textContent = text;
  o.value = value ?? text;
  return o;
};

{
  // happy-dom's select.add ignores a numeric index; the code-block node view relies on it.
  const proto = Object.getPrototypeOf(win.document.createElement('select'));
  const add = proto.add;
  proto.add = function (el, before) {
    return typeof before === 'number' ? this.insertBefore(el, this.children[before] ?? null) : add.call(this, el, before);
  };
}

const { createServer } = await import('vite');
const { svelte } = await import('@sveltejs/vite-plugin-svelte');
const server = await createServer({
  root,
  configFile: false,
  plugins: [svelte()],
  appType: 'custom',
  logLevel: 'error',
  server: { middlewareMode: true, hmr: false, watch: null },
  optimizeDeps: { noDiscovery: true, include: [] },
});

const { createEditor } = await server.ssrLoadModule('/src/lib/editor/create.ts');
const { normalizeDoc } = await server.ssrLoadModule('/src/lib/editor/plain.ts');
const { TextSelection } = await server.ssrLoadModule('@tiptap/pm/state');
const { SCENARIOS } = await import('./scenarios.mjs');

let clock = 1_000_000;
Date.now = () => clock;

/** Absolute position of `[n-th textblock, offset]`. */
function loc(doc, [n, offset]) {
  let i = 0;
  let found = null;
  doc.descendants((node, pos) => {
    if (found !== null) return false;
    if (node.isTextblock) {
      if (i === n) found = pos + 1 + offset;
      i++;
      return false;
    }
    return true;
  });
  if (found === null) throw new Error(`no textblock ${n}`);
  return found;
}

function run(scenario) {
  const element = document.createElement('div');
  document.body.append(element);
  const editor = createEditor({
    element,
    content: normalizeDoc(scenario.doc, ''),
    autofocus: false,
    onUpdate: () => {},
  });
  const view = editor.view;
  const steps = [];
  const expect = [];
  const start = editor.getJSON();
  for (const raw of scenario.steps) {
    const step = { ...raw };
    if (step.op === 'tick') {
      clock += step.ms;
      continue;
    }
    clock += 50;
    step.time = clock;
    const { state } = view;
    let applied = true;
    switch (step.op) {
      case 'select': {
        const anchor = loc(state.doc, step.at);
        const head = step.to ? loc(state.doc, step.to) : anchor;
        step.anchor = anchor;
        step.head = head;
        view.dispatch(state.tr.setSelection(TextSelection.create(state.doc, anchor, head)));
        break;
      }
      case 'insertText':
        view.dispatch(state.tr.insertText(step.text));
        break;
      case 'splitBlock':
        applied = editor.commands.splitBlock();
        break;
      case 'splitListItem':
        applied = editor.commands.splitListItem('listItem');
        break;
      case 'backspace': {
        const { empty, from, $from } = state.selection;
        if (!empty) applied = editor.commands.deleteSelection();
        else if ($from.parentOffset > 0) view.dispatch(state.tr.delete(from - 1, from));
        else applied = editor.commands.joinBackward();
        break;
      }
      case 'deleteForward': {
        const { empty, from, $from } = state.selection;
        if (!empty) applied = editor.commands.deleteSelection();
        else if ($from.parentOffset < $from.parent.content.size) view.dispatch(state.tr.delete(from, from + 1));
        else applied = editor.commands.joinForward();
        break;
      }
      case 'toggleMark':
        applied = editor.commands.toggleMark(step.mark);
        break;
      case 'setTextColor':
        applied = editor.commands.setMark('textColor', { color: step.color });
        break;
      case 'toggleHeading':
        applied = editor.commands.toggleHeading({ level: step.level });
        break;
      case 'setParagraph':
        applied = editor.commands.setParagraph();
        break;
      case 'toggleBulletList':
        applied = editor.commands.toggleBulletList();
        break;
      case 'toggleOrderedList':
        applied = editor.commands.toggleOrderedList();
        break;
      case 'liftListItem':
        applied = editor.commands.liftListItem('listItem');
        break;
      case 'undo':
        applied = editor.commands.undo();
        break;
      case 'redo':
        applied = editor.commands.redo();
        break;
      default:
        throw new Error(`unknown op ${step.op}`);
    }
    const sel = view.state.selection;
    steps.push(step);
    expect.push({ applied: applied !== false, doc: editor.getJSON(), selection: [sel.anchor, sel.head] });
  }
  editor.destroy();
  element.remove();
  return { name: scenario.name, doc: start, steps, expect };
}

const out = join(here, 'fixtures');
rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });
let n = 0;
for (const s of SCENARIOS) {
  const fixture = run(s);
  if (/[^\x00-\x7f]/.test(JSON.stringify(fixture))) throw new Error(`${s.name}: fixtures must be ASCII`);
  writeFileSync(join(out, `${s.name}.json`), JSON.stringify(fixture, null, 1) + '\n');
  n++;
}
console.log(`oracle: wrote ${n} fixtures to ${out}`);
await server.close();
process.exit(0);
