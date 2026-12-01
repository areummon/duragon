// Scripted input sequences. `at` and `to` are `[textblock index in reading order (title = 0), offset]`.
const t = (text, ...marks) => ({ type: 'text', text, ...(marks.length ? { marks: marks.map((type) => ({ type })) } : {}) });
const p = (...c) => ({ type: 'paragraph', ...(c.length ? { content: c } : {}) });
const h = (level, ...c) => ({ type: 'heading', attrs: { level }, content: c });
const li = (...blocks) => ({ type: 'listItem', content: blocks });
const ul = (...items) => ({ type: 'bulletList', content: items });
const ol = (...items) => ({ type: 'orderedList', attrs: { start: 1, type: null }, content: items });
const bq = (...blocks) => ({ type: 'blockquote', content: blocks });
const code = (language, text) => ({ type: 'codeBlock', attrs: { language }, content: [t(text)] });
const doc = (title, ...blocks) => ({ type: 'doc', content: [{ type: 'title', content: title ? [t(title)] : [] }, ...blocks] });

const sel = (at, to) => ({ op: 'select', at, ...(to ? { to } : {}) });
const type = (text) => ({ op: 'insertText', text });
const op = (name, extra = {}) => ({ op: name, ...extra });
const tick = (ms) => ({ op: 'tick', ms });

const plain = doc('Hello', p(t('alpha beta')), p(t('gamma')));
const lists = doc('Lists', p(t('intro')), ul(li(p(t('one'))), li(p(t('two'))), li(p(t('three')))), p(t('outro')));
const nested = doc('Nested', ul(li(p(t('a')), ul(li(p(t('b'))), li(p(t('c'))))), li(p(t('d')))));
const nested2 = doc('Nested', p(t('before')), ul(li(p(t('a')), ul(li(p(t('b'))), li(p(t('c'))))), li(p(t('d')))), p(t('after')));
const cjk = doc('Ttl', p(t('日本語のテキスト')), p(t('a😀b👍🏽c é')), p(t('end')));
const br = { type: 'hardBreak' };

export const SCENARIOS = [
  { name: 'type-mid-paragraph', doc: plain, steps: [sel([1, 5]), type('X')] },
  { name: 'type-run-then-undo', doc: plain, steps: [sel([1, 5]), type('a'), type('b'), type('c'), op('undo')] },
  {
    name: 'type-groups-by-time',
    doc: plain,
    steps: [sel([1, 5]), type('a'), type('b'), tick(1000), type('c'), op('undo'), op('undo'), op('redo'), op('redo')],
  },
  { name: 'type-distant-edits-split-groups', doc: plain, steps: [sel([1, 0]), type('A'), sel([2, 5]), type('B'), op('undo'), op('undo')] },
  { name: 'type-in-title', doc: plain, steps: [sel([0, 5]), type('!')] },
  { name: 'replace-range-with-text', doc: plain, steps: [sel([1, 0], [1, 5]), type('omega')] },
  { name: 'replace-range-across-blocks', doc: plain, steps: [sel([1, 6], [2, 2]), type('Z')] },
  { name: 'split-mid', doc: plain, steps: [sel([1, 5]), op('splitBlock')] },
  { name: 'split-at-end', doc: plain, steps: [sel([1, 10]), op('splitBlock')] },
  { name: 'split-at-start', doc: plain, steps: [sel([1, 0]), op('splitBlock')] },
  { name: 'split-with-range', doc: plain, steps: [sel([1, 2], [1, 7]), op('splitBlock')] },
  { name: 'split-heading-at-end', doc: doc('H', h(2, t('Head')), p(t('x'))), steps: [sel([1, 4]), op('splitBlock')] },
  { name: 'split-heading-mid', doc: doc('H', h(2, t('Head')), p(t('x'))), steps: [sel([1, 2]), op('splitBlock')] },
  { name: 'split-then-undo', doc: plain, steps: [sel([1, 5]), op('splitBlock'), op('undo')] },
  { name: 'split-in-blockquote', doc: doc('Q', bq(p(t('quoted text')))), steps: [sel([1, 6]), op('splitBlock')] },
  { name: 'split-code-block', doc: doc('C', code('rust', 'fn main')), steps: [sel([1, 2]), op('splitBlock')] },
  { name: 'backspace-in-text', doc: plain, steps: [sel([1, 5]), op('key', { key: 'Backspace' })] },
  { name: 'backspace-joins-paragraphs', doc: plain, steps: [sel([2, 0]), op('key', { key: 'Backspace' })] },
  { name: 'backspace-joins-then-undo', doc: plain, steps: [sel([2, 0]), op('key', { key: 'Backspace' }), op('undo'), op('redo')] },
  {
    name: 'backspace-into-empty-paragraph',
    doc: doc('E', p(t('top')), p(), p(t('below'))),
    steps: [sel([3, 0]), op('key', { key: 'Backspace' })],
  },
  { name: 'backspace-empty-line-joins-up', doc: doc('E', p(t('top')), p(), p(t('below'))), steps: [sel([2, 0]), op('key', { key: 'Backspace' })] },
  { name: 'backspace-heading-onto-paragraph', doc: doc('H', p(t('para')), h(2, t('Head'))), steps: [sel([2, 0]), op('key', { key: 'Backspace' })] },
  { name: 'backspace-paragraph-onto-heading', doc: doc('H', h(2, t('Head')), p(t('para'))), steps: [sel([2, 0]), op('key', { key: 'Backspace' })] },
  { name: 'backspace-range', doc: plain, steps: [sel([1, 2], [1, 8]), op('key', { key: 'Backspace' })] },
  { name: 'backspace-range-across-blocks', doc: plain, steps: [sel([1, 4], [2, 3]), op('key', { key: 'Backspace' })] },
  { name: 'backspace-at-body-start-is-title-guard', doc: plain, steps: [sel([1, 0]), op('key', { key: 'Backspace' })] },
  { name: 'delete-forward-joins', doc: plain, steps: [sel([1, 10]), op('key', { key: 'Delete' })] },
  { name: 'delete-forward-in-text', doc: plain, steps: [sel([1, 3]), op('key', { key: 'Delete' })] },
  { name: 'delete-to-end-restores-last-line', doc: plain, steps: [sel([1, 3], [3, 0]), op('key', { key: 'Backspace' })] },
  { name: 'delete-whole-last-block', doc: plain, steps: [sel([2, 0], [3, 0]), op('key', { key: 'Backspace' })] },
  { name: 'bold-on-selection', doc: plain, steps: [sel([1, 0], [1, 5]), op('toggleMark', { mark: 'bold' })] },
  { name: 'bold-off', doc: doc('B', p(t('bold', 'bold'), t(' plain'))), steps: [sel([1, 0], [1, 4]), op('toggleMark', { mark: 'bold' })] },
  {
    name: 'bold-over-partial-extends',
    doc: doc('B', p(t('bold', 'bold'), t(' plain'))),
    steps: [sel([1, 0], [1, 8]), op('toggleMark', { mark: 'bold' })],
  },
  {
    name: 'mark-order-is-schema-rank',
    doc: plain,
    steps: [
      sel([1, 0], [1, 5]),
      op('toggleMark', { mark: 'underline' }),
      op('toggleMark', { mark: 'italic' }),
      op('toggleMark', { mark: 'bold' }),
      op('toggleMark', { mark: 'strike' }),
    ],
  },
  { name: 'text-color-replaces', doc: plain, steps: [sel([1, 0], [1, 5]), op('setTextColor', { color: 'red' }), op('setTextColor', { color: 'blue' })] },
  {
    name: 'code-mark-excludes-others',
    doc: plain,
    steps: [sel([1, 0], [1, 5]), op('toggleMark', { mark: 'bold' }), op('toggleMark', { mark: 'code' })],
  },
  {
    name: 'bold-over-code-is-noop',
    doc: doc('B', p(t('some code', 'code'))),
    steps: [sel([1, 0], [1, 4]), op('toggleMark', { mark: 'bold' })],
  },
  { name: 'mark-across-blocks', doc: plain, steps: [sel([1, 6], [2, 3]), op('toggleMark', { mark: 'italic' })] },
  { name: 'mark-in-title-refused', doc: plain, steps: [sel([0, 0], [0, 5]), op('toggleMark', { mark: 'bold' })] },
  { name: 'mark-then-undo', doc: plain, steps: [sel([1, 0], [1, 5]), op('toggleMark', { mark: 'bold' }), op('undo'), op('redo')] },
  { name: 'stored-mark-then-type', doc: plain, steps: [sel([1, 5]), op('toggleMark', { mark: 'bold' }), type('XY')] },
  { name: 'type-inherits-mark', doc: doc('B', p(t('bold', 'bold'))), steps: [sel([1, 4]), type('er')] },
  { name: 'heading-level-2', doc: plain, steps: [sel([1, 3]), op('toggleHeading', { level: 2 })] },
  { name: 'heading-toggle-back', doc: plain, steps: [sel([1, 3]), op('toggleHeading', { level: 2 }), op('toggleHeading', { level: 2 })] },
  { name: 'heading-change-level', doc: plain, steps: [sel([1, 3]), op('toggleHeading', { level: 1 }), op('toggleHeading', { level: 3 })] },
  { name: 'heading-over-two-blocks', doc: plain, steps: [sel([1, 2], [2, 2]), op('toggleHeading', { level: 4 })] },
  { name: 'heading-then-undo', doc: plain, steps: [sel([1, 3]), op('toggleHeading', { level: 2 }), op('undo')] },
  { name: 'heading-in-title-refused', doc: plain, steps: [sel([0, 2]), op('toggleHeading', { level: 2 })] },
  { name: 'set-paragraph-from-heading', doc: doc('H', h(3, t('Head'))), steps: [sel([1, 1]), op('setParagraph')] },
  { name: 'wrap-bullet-list', doc: plain, steps: [sel([1, 3]), op('toggleBulletList')] },
  { name: 'wrap-ordered-list', doc: plain, steps: [sel([1, 3]), op('toggleOrderedList')] },
  { name: 'wrap-two-paragraphs', doc: plain, steps: [sel([1, 2], [2, 2]), op('toggleBulletList')] },
  { name: 'wrap-then-lift', doc: plain, steps: [sel([1, 3]), op('toggleBulletList'), op('toggleBulletList')] },
  { name: 'wrap-then-undo', doc: plain, steps: [sel([1, 3]), op('toggleBulletList'), op('undo')] },
  { name: 'wrap-joins-list-before', doc: lists, steps: [sel([5, 2]), op('toggleBulletList')] },
  { name: 'wrap-joins-list-after', doc: lists, steps: [sel([1, 2]), op('toggleBulletList')] },
  { name: 'wrap-other-type-no-join', doc: lists, steps: [sel([5, 2]), op('toggleOrderedList')] },
  { name: 'bullet-to-ordered', doc: lists, steps: [sel([3, 1]), op('toggleOrderedList')] },
  { name: 'lift-middle-item', doc: lists, steps: [sel([3, 1]), op('liftListItem')] },
  { name: 'lift-first-item', doc: lists, steps: [sel([2, 1]), op('liftListItem')] },
  { name: 'lift-last-item', doc: lists, steps: [sel([4, 1]), op('liftListItem')] },
  { name: 'lift-two-items', doc: lists, steps: [sel([2, 1], [3, 1]), op('liftListItem')] },
  { name: 'lift-nested-item', doc: nested, steps: [sel([2, 0]), op('liftListItem')] },
  { name: 'lift-nested-first-with-siblings', doc: nested, steps: [sel([2, 0]), op('liftListItem'), op('undo')] },
  { name: 'toggle-list-off-top-level', doc: lists, steps: [sel([3, 0]), op('toggleBulletList')] },
  { name: 'split-list-item-mid', doc: lists, steps: [sel([3, 1]), op('splitListItem')] },
  { name: 'split-list-item-end', doc: lists, steps: [sel([3, 3]), op('splitListItem')] },
  { name: 'split-list-item-start', doc: lists, steps: [sel([3, 0]), op('splitListItem')] },
  { name: 'split-list-item-empty-last-exits', doc: doc('L', ul(li(p(t('one'))), li(p()))), steps: [sel([2, 0]), op('splitListItem')] },
  { name: 'type-in-list-then-undo', doc: lists, steps: [sel([2, 3]), type('!'), op('splitListItem'), type('new'), op('undo')] },
  { name: 'ordered-start-kept-on-lift', doc: doc('O', { type: 'orderedList', attrs: { start: 3, type: null }, content: [li(p(t('x'))), li(p(t('y')))] }), steps: [sel([1, 0]), op('liftListItem')] },
  { name: 'full-session', doc: plain, steps: [sel([1, 10]), op('splitBlock'), type('new line'), op('toggleHeading', { level: 2 }), op('splitBlock'), type('body'), op('toggleBulletList'), op('undo'), op('undo'), op('redo')] },

  // ----- history grouping (the verifier's four, and the rest of the adjacency rule) -----
  {
    name: 'hist-wrap-after-typing',
    doc: plain,
    steps: [sel([1, 10]), op('splitBlock'), type('new line'), op('toggleHeading', { level: 2 }), op('splitBlock'), type('body'), op('toggleBulletList'), op('undo'), op('undo'), op('redo')],
  },
  { name: 'hist-type-then-bold', doc: doc('Hello', p(t('alpha beta'))), steps: [sel([1, 10]), type('x'), type('y'), sel([1, 0], [1, 12]), op('toggleMark', { mark: 'bold' }), op('undo')] },
  { name: 'hist-type-then-heading', doc: doc('Hello', p(t('alpha beta'))), steps: [sel([1, 10]), type('x'), op('toggleHeading', { level: 1 }), op('undo')] },
  { name: 'hist-retype-at-word-start', doc: doc('Hello', p(t('alpha beta'))), steps: [sel([1, 5]), type('a'), type('b'), type('c'), sel([1, 5]), type('Z'), op('undo')] },
  { name: 'hist-mark-then-type', doc: plain, steps: [sel([1, 0], [1, 5]), op('toggleMark', { mark: 'bold' }), sel([1, 5]), type('x'), op('undo'), op('undo')] },
  { name: 'hist-heading-then-type', doc: plain, steps: [sel([1, 5]), op('toggleHeading', { level: 2 }), type('x'), op('undo')] },
  { name: 'hist-split-then-type', doc: plain, steps: [sel([1, 5]), op('splitBlock'), type('x'), op('undo'), op('undo')] },
  { name: 'hist-undo-redo-then-type', doc: plain, steps: [sel([1, 5]), type('a'), type('b'), op('undo'), op('redo'), type('c'), op('undo')] },
  { name: 'hist-list-then-type', doc: plain, steps: [sel([1, 5]), op('toggleBulletList'), type('x'), op('undo')] },
  { name: 'hist-bold-over-code-noop-step', doc: doc('B', p(t('some code', 'code'))), steps: [sel([1, 0], [1, 4]), op('toggleMark', { mark: 'bold' }), op('undo')] },

  // ----- edits that are not recorded (addToHistory: false), between and after recorded ones -----
  {
    name: 'quiet-between-steps-of-one-event',
    doc: plain,
    steps: [sel([1, 10]), op('insertMany', { edits: [{ at: [1, 10], text: 'XY' }, { at: [1, 0], text: 'Z' }] }), op('quietInsert', { at: [1, 11], text: 'QQQ' }), op('undo')],
  },
  {
    name: 'quiet-between-two-typed-runs',
    doc: plain,
    steps: [sel([1, 10]), type('a'), type('b'), op('quietInsert', { at: [1, 10], text: 'QQ' }), op('undo')],
  },
  {
    name: 'quiet-before-recorded-edit',
    doc: plain,
    steps: [op('quietInsert', { at: [1, 0], text: 'Q' }), sel([1, 6]), type('x'), op('undo'), op('redo')],
  },
  {
    name: 'quiet-after-undo-then-redo',
    doc: plain,
    steps: [sel([1, 10]), type('a'), op('undo'), op('quietInsert', { at: [1, 0], text: 'Q' }), op('redo'), op('undo')],
  },
  {
    name: 'quiet-across-two-events',
    doc: plain,
    steps: [sel([1, 10]), type('a'), sel([2, 5]), type('b'), op('quietInsert', { at: [1, 3], text: 'QQ' }), op('undo'), op('undo')],
  },

  // ----- deleting and typing across depths -----
  { name: 'xdepth-para-into-item', doc: lists, steps: [sel([1, 2], [3, 1]), op('key', { key: 'Backspace' })] },
  { name: 'xdepth-item-into-para', doc: lists, steps: [sel([3, 1], [5, 2]), op('key', { key: 'Backspace' })] },
  { name: 'xdepth-nested-into-para', doc: nested2, steps: [sel([3, 0], [6, 2]), op('key', { key: 'Backspace' })] },
  { name: 'xdepth-para-into-nested', doc: nested2, steps: [sel([1, 3], [3, 1]), op('key', { key: 'Backspace' })] },
  { name: 'xdepth-type-over', doc: lists, steps: [sel([3, 1], [5, 2]), type('Z')] },
  { name: 'xdepth-type-over-undo', doc: lists, steps: [sel([3, 1], [5, 2]), type('Z'), op('undo')] },
  { name: 'xdepth-delete-key', doc: lists, steps: [sel([1, 2], [4, 3]), op('key', { key: 'Delete' })] },
  { name: 'xdepth-quote-into-para', doc: doc('Q', p(t('before')), bq(p(t('quoted'))), p(t('after'))), steps: [sel([1, 3], [3, 3]), type('Z')] },
  { name: 'xdepth-code-into-para', doc: doc('C', p(t('before')), code('rust', 'fn main'), p(t('after'))), steps: [sel([1, 3], [3, 3]), op('key', { key: 'Backspace' })] },
  { name: 'select-all-delete', doc: plain, steps: [sel([0, 0], [3, 0]), op('deleteSelection')] },

  // ----- Backspace and Delete through the real keymap -----
  { name: 'key-bs-start-of-list-para', doc: lists, steps: [sel([5, 0]), op('key', { key: 'Backspace' })], divergent: 'ListKeymap Backspace (E4): the paragraph after a list joins its last item' },
  { name: 'key-bs-start-middle-item', doc: lists, steps: [sel([3, 0]), op('key', { key: 'Backspace' })], divergent: 'ListKeymap Backspace (E4): lifts the item out of the list' },
  { name: 'key-bs-start-first-item', doc: lists, steps: [sel([2, 0]), op('key', { key: 'Backspace' })] },
  { name: 'key-bs-start-nested-first', doc: nested2, steps: [sel([3, 0]), op('key', { key: 'Backspace' })], divergent: 'ListKeymap Backspace (E4): moves the nested item up a level' },
  { name: 'key-bs-empty-last-line-up', doc: plain, steps: [sel([3, 0]), op('key', { key: 'Backspace' })] },
  { name: 'key-delete-before-last-line', doc: plain, steps: [sel([2, 5]), op('key', { key: 'Delete' })] },
  { name: 'key-delete-at-title-end', doc: plain, steps: [sel([0, 5]), op('key', { key: 'Delete' })] },
  { name: 'joinBackward-middle-item', doc: lists, steps: [sel([3, 0]), op('joinBackward')] },
  { name: 'joinBackward-first-item', doc: lists, steps: [sel([2, 0]), op('joinBackward')] },
  { name: 'joinForward-end-of-item', doc: lists, steps: [sel([3, 3]), op('joinForward')] },
  { name: 'joinForward-into-list', doc: lists, steps: [sel([1, 5]), op('joinForward')] },

  // ----- emoji and CJK (UTF-16 offsets on the oracle side, bytes on ours) -----
  { name: 'cjk-bold-range', doc: cjk, steps: [sel([1, 1], [1, 4]), op('toggleMark', { mark: 'bold' })] },
  { name: 'cjk-type-mid', doc: cjk, steps: [sel([1, 3]), type('漢字'), type('🎉'), op('undo')] },
  { name: 'emoji-split-after', doc: cjk, steps: [sel([2, 3]), op('splitBlock')] },
  { name: 'emoji-italic-surrogates', doc: cjk, steps: [sel([2, 1], [2, 9]), op('toggleMark', { mark: 'italic' })] },
  { name: 'emoji-backspace', doc: cjk, steps: [sel([2, 3]), op('key', { key: 'Backspace' })] },
  { name: 'emoji-delete-forward', doc: cjk, steps: [sel([2, 1]), op('key', { key: 'Delete' })] },
  { name: 'emoji-range-delete-across', doc: cjk, steps: [sel([1, 2], [2, 3]), op('key', { key: 'Backspace' })] },

  // ----- marks across a hard break (isMarkActive) -----
  { name: 'br-bold-off', doc: doc('B', p(t('ab', 'bold'), br, t('cd', 'bold'))), steps: [sel([1, 0], [1, 5]), op('toggleMark', { mark: 'bold' })] },
  { name: 'br-bold-on', doc: doc('B', p(t('ab'), br, t('cd'))), steps: [sel([1, 0], [1, 5]), op('toggleMark', { mark: 'bold' }), op('toggleMark', { mark: 'bold' })] },
  { name: 'br-bold-partial', doc: doc('B', p(t('ab'), br, t('cd'))), steps: [sel([1, 1], [1, 4]), op('toggleMark', { mark: 'bold' }), type('X')] },
  { name: 'br-split-bold', doc: doc('B', p(t('ab', 'bold'), br, t('cd', 'bold'))), steps: [sel([1, 2]), op('splitBlock'), type('Q')] },
  { name: 'br-bold-code-excluded', doc: doc('B', p(t('ab', 'bold'), t('cd', 'code'), t('ef', 'bold'))), steps: [sel([1, 0], [1, 6]), op('toggleMark', { mark: 'bold' })] },

  // ----- a doc Tiptap loads but check() rejects: the empty listItem that ProseMirror's own paste leaves -----
  {
    name: 'load-empty-list-item',
    doc: doc('L', p(t('intro')), ul(li(p(t('one'))), { type: 'listItem' }, li(p(t('three'))))),
    invalidDoc: true,
    steps: [sel([1, 2]), type('z'), sel([2, 0]), type('y'), op('toggleMark', { mark: 'bold' }), op('undo'), op('undo')],
  },

  // ----- setNode copies the parent's attrs, so a code block keeps its language -----
  { name: 'set-code-block-keeps-language', doc: doc('C', code('rust', 'fn main'), p(t('x'))), steps: [sel([1, 2]), op('setCodeBlock')] },
  { name: 'set-code-block-from-paragraph', doc: plain, steps: [sel([1, 2]), op('setCodeBlock'), op('undo')] },
  { name: 'set-code-block-from-heading', doc: doc('H', h(2, t('Head')), p(t('x'))), steps: [sel([1, 2]), op('setCodeBlock')] },
  { name: 'set-code-block-across-two-languages', doc: doc('C', code('rust', 'a'), code('js', 'b')), steps: [sel([1, 0], [2, 1]), op('setCodeBlock')] },
  { name: 'set-code-block-toggle-twice', doc: doc('C', code('rust', 'fn main'), p(t('x'))), steps: [sel([1, 2]), op('setCodeBlock'), op('setParagraph'), op('setCodeBlock')] },

  // ----- keymap rules that arrive with E4 -----
  { name: 'key-bs-quote-second-child', doc: doc('Q', bq(p(t('first')), p(t('second')))), steps: [sel([2, 0]), op('key', { key: 'Backspace' })], divergent: 'Blockquote Backspace (E4): the caret at the start of a non-first child lifts that child out of the quote' },
  { name: 'key-bs-quote-second-child-undo', doc: doc('Q', bq(p(t('first')), p(t('second')))), steps: [sel([2, 0]), op('key', { key: 'Backspace' }), op('undo')], divergent: 'Blockquote Backspace (E4): the lift is one history event' },
  { name: 'key-bs-after-quote', doc: doc('Q', bq(p(t('quoted'))), p(t('after'))), steps: [sel([2, 0]), op('key', { key: 'Backspace' })], divergent: 'Blockquote Backspace (E4): the block right after a quote merges its text into the last textblock of the quote' },
  { name: 'key-delete-end-of-list-item', doc: lists, steps: [sel([3, 3]), op('key', { key: 'Delete' })], divergent: 'ListKeymap Delete (E4): the end of an item pulls the text of the next item up' },
  { name: 'key-delete-end-of-last-item', doc: lists, steps: [sel([4, 5]), op('key', { key: 'Delete' })] },
  { name: 'key-delete-end-before-nested', doc: nested2, steps: [sel([2, 1]), op('key', { key: 'Delete' })] },
];
