// Tiptap oracle: runs scripted input sequences through the repo's real editor (src/lib/editor/create.ts, its own
// extensions and plugins) under happy-dom and writes the resulting JSON as fixtures for crates/editor/tests/oracle.rs.
//
//   node crates/editor/oracle/oracle.mjs            writes crates/editor/oracle/fixtures/*.json
//
// Positions are chosen on a textblock grid ([n-th textblock in reading order, UTF-16 offset in it]) and recorded the
// same way, so the Rust side, which counts UTF-8 bytes, converts to its own positions. Selections that are not in a
// textblock are recorded as ['nontext', pos] and only compared for documents of ASCII text.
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

/** `[textblock index, offset]` of an absolute position, or `['nontext', pos]` when it is not in a textblock. */
function grid(doc, pos) {
  let i = 0;
  let out = null;
  doc.descendants((node, p) => {
    if (out) return false;
    if (node.isTextblock) {
      if (pos >= p + 1 && pos <= p + 1 + node.content.size) out = [i, pos - p - 1];
      i++;
      return false;
    }
    return true;
  });
  return out ?? ['nontext', pos];
}

/** A keydown through the view's real key handlers (Tiptap's keymap, ListKeymap, Title, LastLine, ...). */
function sendKey(view, key) {
  const ev = new win.KeyboardEvent('keydown', { key, bubbles: true, cancelable: true });
  return view.someProp('handleKeyDown', (f) => f(view, ev)) ?? false;
}

/** What the browser does when no handler takes the key: remove one code point at a caret. */
function nativeDelete(view, key) {
  const { state } = view;
  const { empty, from, $from } = state.selection;
  if (!empty) return false;
  if (key === 'Backspace' && $from.parentOffset > 0) {
    const before = $from.parent.textBetween(0, $from.parentOffset, '￼', '￼');
    const cp = before.codePointAt(before.length - 2);
    view.dispatch(state.tr.delete(from - (cp !== undefined && cp > 0xffff ? 2 : 1), from));
    return true;
  }
  if (key === 'Delete' && $from.parentOffset < $from.parent.content.size) {
    const after = $from.parent.textBetween($from.parentOffset, $from.parent.content.size, '￼', '￼');
    const cp = after.codePointAt(0);
    view.dispatch(state.tr.delete(from, from + (cp !== undefined && cp > 0xffff ? 2 : 1)));
    return true;
  }
  return false;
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
    let note = '';
    switch (step.op) {
      case 'select': {
        const anchor = loc(state.doc, step.at);
        const head = step.to ? loc(state.doc, step.to) : anchor;
        view.dispatch(state.tr.setSelection(TextSelection.create(state.doc, anchor, head)));
        break;
      }
      case 'insertText':
        view.dispatch(state.tr.insertText(step.text));
        break;
      case 'insertMany': {
        const tr = state.tr;
        for (const e of step.edits) tr.insertText(e.text, loc(tr.doc, e.at));
        view.dispatch(tr);
        break;
      }
      case 'quietInsert':
        view.dispatch(state.tr.insertText(step.text, loc(state.doc, step.at)).setMeta('addToHistory', false));
        break;
      case 'splitBlock':
        applied = editor.commands.splitBlock();
        break;
      case 'splitListItem':
        applied = editor.commands.splitListItem('listItem');
        break;
      case 'key': {
        const handled = sendKey(view, step.key);
        note = handled ? 'keymap' : 'native';
        if (!handled) applied = nativeDelete(view, step.key);
        break;
      }
      case 'joinBackward':
        applied = editor.commands.joinBackward();
        break;
      case 'joinForward':
        applied = editor.commands.joinForward();
        break;
      case 'deleteSelection':
        applied = editor.commands.deleteSelection();
        break;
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
      case 'setCodeBlock':
        applied = editor.commands.setCodeBlock();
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
    expect.push({ applied: applied !== false, note, doc: editor.getJSON(), selection: [grid(view.state.doc, sel.anchor), grid(view.state.doc, sel.head)] });
  }
  editor.destroy();
  element.remove();
  return { name: scenario.name, divergent: scenario.divergent ?? null, ...(scenario.invalidDoc ? { invalidDoc: true } : {}), doc: start, steps, expect };
}

/** The real schema from create.ts: each node's content expression and its ContentMatch DFA, and the marks in rank order. */
function dumpSchema() {
  const element = document.createElement('div');
  document.body.append(element);
  const editor = createEditor({ element, content: normalizeDoc({ type: 'doc', content: [] }, ''), autofocus: false, onUpdate: () => {} });
  const { schema } = editor;
  const nodes = Object.entries(schema.nodes).map(([name, type]) => {
    const states = [];
    const ids = new Map();
    const id = (m) => {
      if (!ids.has(m)) {
        ids.set(m, states.length);
        states.push(m);
      }
      return ids.get(m);
    };
    id(type.contentMatch);
    const dfa = [];
    for (let i = 0; i < states.length; i++) {
      const m = states[i];
      dfa.push({ validEnd: m.validEnd, edges: m.next.map((e) => [e.type.name, id(e.next)]) });
    }
    const marks = Object.keys(schema.marks).filter((m) => type.allowsMarkType(schema.marks[m]));
    return { name, content: type.spec.content ?? '', inline: type.isInline, textblock: type.isTextblock, leaf: type.isLeaf, marks, dfa };
  });
  const marks = Object.entries(schema.marks).map(([name, mt]) => ({ name, rank: mt.rank, inclusive: mt.spec.inclusive ?? true }));
  editor.destroy();
  element.remove();
  return { nodes, marks };
}
writeFileSync(join(here, 'schema.json'), JSON.stringify(dumpSchema(), null, 1) + '\n');

const out = join(here, 'fixtures');
rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });
let n = 0;
for (const s of SCENARIOS) {
  const fixture = run(s);
  writeFileSync(join(out, `${s.name}.json`), JSON.stringify(fixture, null, 1) + '\n');
  n++;
}
console.log(`oracle: wrote ${n} fixtures to ${out}`);
await server.close();
process.exit(0);
