#!/usr/bin/env node
// Run after convert-dc.mjs: points the design's cross-page links at this project's pages.
import { readFileSync, writeFileSync } from 'node:fs';
const edits = [
  ['src/muster/Muster.jsx', "window.location.href='Muster Admin.dc.html'", "window.location.href='admin.html'"],
  ['src/muster/Muster.jsx', ",it('palette','Design system reference','',()=>{window.location.href='Muster Design System.dc.html'})", ''],
  ['src/admin/AdminTemplate.jsx', 'href="Muster v2.dc.html"', 'href="index.html"'],
];
for (const [file, from, to] of edits) {
  const s = readFileSync(file, 'utf8');
  if (!s.includes(from)) { console.warn('patch-generated: not found in', file, '→', from.slice(0, 60)); continue; }
  writeFileSync(file, s.split(from).join(to));
}
console.log('patch-generated: done');
