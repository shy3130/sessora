#!/usr/bin/env node
import { existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

// Existing client configurations can still point here. All execution is Rust.
const binary = fileURLToPath(new URL('../dist/sessora', import.meta.url));
if (!existsSync(binary)) {
  process.stderr.write('Sessora 尚未构建。请先运行 ./scripts/build.sh。\n');
  process.exit(1);
}
process.execve(binary, [binary, ...process.argv.slice(2)], process.env);
