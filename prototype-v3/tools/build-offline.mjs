#!/usr/bin/env node
// Builds dist-offline/index.html (client) and dist-offline/admin.html (server admin).
// Each file is self-contained (JS, CSS, fonts and icons inlined) and opens from disk with a double-click.
import { build } from 'vite';
import { rmSync } from 'node:fs';
rmSync('dist-offline', { recursive: true, force: true });
for (const page of ['index', 'admin']) {
  process.env.PAGE = page;
  await build({ mode: 'offline', logLevel: 'warn' });
  console.log('built dist-offline/' + page + '.html');
}
