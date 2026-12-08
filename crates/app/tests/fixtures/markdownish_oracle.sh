#!/bin/sh
# Rewrites markdownish_expected.json by running master's `markdownish` (src/lib/editor/plain.ts) under node.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git -C "$here" show master:src/lib/editor/plain.ts > "$work/plain.ts"
cat > "$work/run.ts" <<'TS'
import { readFileSync } from 'node:fs';
import { markdownish } from './plain.ts';
const docs = JSON.parse(readFileSync(process.argv[2], 'utf8'));
console.log(JSON.stringify(docs.map((d: unknown) => markdownish(d))));
TS
node --experimental-strip-types --no-warnings "$work/run.ts" "$here/markdownish_docs.json" > "$here/markdownish_expected.json"
