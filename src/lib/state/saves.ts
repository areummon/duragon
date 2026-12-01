import { getBackend } from '../api/backend';
import { blockTexts } from '../editor/plain';
import { upsertMeta } from './notes.svelte';
import { showToast } from './toast.svelte';

const RETRY = 3000;

/** Each note's newest words, until they are stored. */
const waiting = new Map<string, unknown>();
/** The saves on their way, at most one per note, so an older one never lands on a newer one. */
const storing = new Map<string, Promise<void>>();
const retries = new Map<string, number>();
const suppressed = new Set<string>();
const exclusiveQueue = new Map<string, Promise<void>>();
/** Told once, until a save works again. */
let told = false;

export function keepWords(id: string, doc: unknown): boolean {
  if (suppressed.has(id)) return false;
  waiting.set(id, doc);
  return true;
}

/** Stores what waits for a note. Rejects when it can't be stored, and then keeps trying. */
export async function storeNote(id: string): Promise<void> {
  if (suppressed.has(id)) return;
  let run = storing.get(id);
  if (!run) {
    if (!waiting.has(id)) return;
    storing.set(id, (run = store(id)));
  }
  await run;
}

export async function waitHold(id: string): Promise<void> {
  while (exclusiveQueue.has(id)) {
    await exclusiveQueue.get(id);
  }
}

export async function holdNote<T>(id: string, work: () => Promise<T>): Promise<T> {
  const prev = exclusiveQueue.get(id);
  let release!: () => void;
  const mine = new Promise<void>((resolve) => {
    release = resolve;
  });
  const tail = prev ? prev.then(() => mine) : mine;
  exclusiveQueue.set(id, tail);
  if (prev) await prev;
  try {
    while (waiting.has(id) || storing.has(id)) {
      await storeNote(id);
    }
    suppressed.add(id);
    return await work();
  } finally {
    suppressed.delete(id);
    release();
    if (exclusiveQueue.get(id) === tail) exclusiveQueue.delete(id);
  }
}

async function store(id: string) {
  window.clearTimeout(retries.get(id));
  retries.delete(id);
  try {
    const be = await getBackend();
    while (waiting.has(id)) {
      const doc = waiting.get(id);
      try {
        const blocks = blockTexts(doc);
        const title = blocks[0] ?? '';
        const plain = blocks.length ? blocks.join('\n') : '';
        upsertMeta(await be.saveNote(id, title, doc, plain));
      } catch (e) {
        if (waiting.get(id) === doc) throw e;
      }
      if (waiting.get(id) === doc) waiting.delete(id);
      told = false;
    }
  } catch (e) {
    if (!told) showToast('Your last words couldn’t be saved. Trying again.');
    told = true;
    retries.set(id, window.setTimeout(() => void storeNote(id).catch(() => {}), RETRY));
    throw e;
  } finally {
    storing.delete(id);
  }
}
