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
  { name: 'backspace-in-text', doc: plain, steps: [sel([1, 5]), op('backspace')] },
  { name: 'backspace-joins-paragraphs', doc: plain, steps: [sel([2, 0]), op('backspace')] },
  { name: 'backspace-joins-then-undo', doc: plain, steps: [sel([2, 0]), op('backspace'), op('undo'), op('redo')] },
  {
    name: 'backspace-into-empty-paragraph',
    doc: doc('E', p(t('top')), p(), p(t('below'))),
    steps: [sel([3, 0]), op('backspace')],
  },
  { name: 'backspace-empty-line-joins-up', doc: doc('E', p(t('top')), p(), p(t('below'))), steps: [sel([2, 0]), op('backspace')] },
  { name: 'backspace-heading-onto-paragraph', doc: doc('H', p(t('para')), h(2, t('Head'))), steps: [sel([2, 0]), op('backspace')] },
  { name: 'backspace-paragraph-onto-heading', doc: doc('H', h(2, t('Head')), p(t('para'))), steps: [sel([2, 0]), op('backspace')] },
  { name: 'backspace-range', doc: plain, steps: [sel([1, 2], [1, 8]), op('backspace')] },
  { name: 'backspace-range-across-blocks', doc: plain, steps: [sel([1, 4], [2, 3]), op('backspace')] },
  { name: 'backspace-at-body-start-is-title-guard', doc: plain, steps: [sel([1, 0]), op('backspace')] },
  { name: 'delete-forward-joins', doc: plain, steps: [sel([1, 10]), op('deleteForward')] },
  { name: 'delete-forward-in-text', doc: plain, steps: [sel([1, 3]), op('deleteForward')] },
  { name: 'delete-to-end-restores-last-line', doc: plain, steps: [sel([1, 3], [3, 0]), op('backspace')] },
  { name: 'delete-whole-last-block', doc: plain, steps: [sel([2, 0], [3, 0]), op('backspace')] },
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
  { name: 'full-session', doc: plain, steps: [sel([1, 10]), op('splitBlock'), type('new line'), op('toggleHeading', { level: 2 }), op('splitBlock'), type('body'), tick(600), op('toggleBulletList'), op('undo'), op('undo'), op('redo')] },
];
