#!/usr/bin/env node
// Converts a Claude Design component (*.dc.html) into plain React files:
//   <Name>Template.jsx  – the template as JSX (pure function of the vals object)
//   <Name>.jsx          – the logic class, extending React.Component
//   <Name>.css          – helmet <style> rules + generated :hover/:focus classes
// Usage: node tools/convert-dc.mjs ../design-source/Muster.dc.html Muster src/muster
// The generated files are already committed; re-run only if you edit the .dc.html source.
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { join } from 'node:path';

const [, , input = '../design-source/Muster.dc.html', name = 'Muster', outDir = 'src/muster'] = process.argv;
const html = readFileSync(input, 'utf8');
const RESERVED = new Set(['in', 'do', 'if', 'for', 'new', 'var', 'let', 'case', 'class', 'const', 'default', 'delete', 'function', 'return', 'switch', 'this', 'typeof', 'void', 'while', 'with', 'yield', 'export', 'import', 'super', 'enum', 'await', 'catch', 'try', 'finally', 'break', 'continue', 'else', 'instanceof', 'throw', 'debugger', 'extends']);
const VOID = new Set(['input', 'br', 'img', 'meta', 'link', 'hr']);
const ATTR = { tabindex: 'tabIndex', class: 'className', for: 'htmlFor', readonly: 'readOnly', maxlength: 'maxLength', colspan: 'colSpan' };

const a = html.indexOf('<x-dc>') + 6;
const b = html.indexOf('</x-dc>');
let tpl = html.slice(a, b);
const logic = (html.slice(b).match(/<script[^>]*data-dc-script[^>]*>([\s\S]*?)<\/script>/) || [, ''])[1];
const helmet = (tpl.match(/<helmet>([\s\S]*?)<\/helmet>/) || [, ''])[1];
tpl = tpl.replace(/<helmet>[\s\S]*?<\/helmet>/, '').replace(/<!--[\s\S]*?-->/g, '');
const css = (helmet.match(/<style>([\s\S]*?)<\/style>/) || [, ''])[1];

// Tokenise (templates are canonical: double-quoted attributes, explicit closing tags).
const tokRe = /<(\/?)([a-zA-Z][\w-]*)((?:\s+[\w:-]+(?:="[^"]*")?)*)\s*(\/?)>/g;
const root = { name: '#root', kids: [] };
const stack = [root];
let last = 0;
let m;
while ((m = tokRe.exec(tpl))) {
  const top = stack[stack.length - 1];
  if (m.index > last) top.kids.push({ text: tpl.slice(last, m.index) });
  last = tokRe.lastIndex;
  if (m[1]) { if (VOID.has(m[2])) continue; const open = stack.pop(); if (open.name !== m[2]) throw new Error(`Mismatched </${m[2]}> (open: ${open.name})`); continue; }
  const attrs = [...m[3].matchAll(/([\w:-]+)(?:="([^"]*)")?/g)].map((x) => [x[1], x[2] === undefined ? null : x[2]]);
  const node = { name: m[2], attrs, kids: [] };
  top.kids.push(node);
  if (!m[4] && !VOID.has(m[2])) stack.push(node);
}
if (last < tpl.length) root.kids.push({ text: tpl.slice(last) });

const pseudo = [];
const pseudoClass = (kind, decl) => { let i = pseudo.findIndex((p) => p.kind === kind && p.decl === decl); if (i < 0) { pseudo.push({ kind, decl }); i = pseudo.length - 1; } return `dc-${kind}${i}`; };
const safe = (v) => (RESERVED.has(v) ? `${v}_` : v);
const path = (p, scope) => {
  p = p.trim();
  if (p === 'true' || p === 'false' || /^-?\d+(\.\d+)?$/.test(p) || /^'.*'$/.test(p)) return p;
  const [head, ...rest] = p.split('.');
  return [scope.includes(head) ? safe(head) : `v.${head}`, ...rest].join('?.');
};
const HOLE = /\{\{\s*([^}]+?)\s*\}\}/g;
const hasHole = (s) => /\{\{[^}]+\}\}/.test(s);
const whole = (s) => (s.match(/^\s*\{\{\s*([^}]+?)\s*\}\}\s*$/) || [])[1] ?? null;
const interp = (s, scope) => '`' + s.split(HOLE).map((part, i) => (i % 2 ? `\${S(${path(part, scope)})}` : part.replace(/[`\\$]/g, (c) => '\\' + c))).join('') + '`';
const camel = (p) => (p.startsWith('--') ? p : p.replace(/^-(webkit|moz|ms)-/, (_, v) => v[0].toUpperCase() + v.slice(1) + '-').replace(/-([a-z])/g, (_, c) => c.toUpperCase()));
const styleObj = (s, scope) => {
  const w = whole(s);
  if (w) return `{${path(w, scope)}}`;
  const decls = []; let depth = 0; let cur = '';
  for (const ch of s) { if (ch === '(' || ch === '{') depth++; if (ch === ')' || ch === '}') depth--; if (ch === ';' && depth === 0) { decls.push(cur); cur = ''; } else cur += ch; }
  if (cur.trim()) decls.push(cur);
  const props = decls.map((d) => { const i = d.indexOf(':'); if (i < 0) return null; const k = d.slice(0, i).trim(); const val = d.slice(i + 1).trim(); return `${JSON.stringify(camel(k))}:${hasHole(val) ? interp(val, scope) : JSON.stringify(val)}`; }).filter(Boolean);
  return `{{${props.join(',')}}}`;
};
const escText = (t) => t.replace(/[{}]/g, (c) => `{'${c}'}`);

function gen(n, scope, depth) {
  if (n.text !== undefined) {
    if (!n.text.trim()) return n.text.includes('\n') ? '' : ' ';
    return n.text.split(HOLE).map((part, i) => (i % 2 ? `{S(${path(part, scope)})}` : escText(part))).join('').replace(/\s*\n\s*/g, ' ');
  }
  const A = Object.fromEntries(n.attrs);
  if (n.name === 'sc-for') {
    const as = A.as || 'item';
    const inner = [...scope, as];
    return `{(${path(whole(A.list), scope)}||[]).map((${safe(as)},$i${depth})=>(<React.Fragment key={$i${depth}}>${n.kids.map((k) => gen(k, inner, depth + 1)).join('')}</React.Fragment>))}`;
  }
  const kids = () => n.kids.map((k) => gen(k, scope, depth + 1)).join('');
  if (n.name === 'sc-if') return `{(${path(whole(A.value), scope)})?(<>${kids()}</>):null}`;
  const out = []; const cls = [];
  for (const [k0, val] of n.attrs) {
    let k = ATTR[k0] || k0;
    if (k.startsWith('hint-')) continue;
    if (k.startsWith('style-')) { cls.push(pseudoClass(k.slice(6), val)); continue; }
    if (val === null) { out.push(k); continue; }
    if (k === 'style') { out.push(`style=${styleObj(val, scope)}`); continue; }
    if ((k === 'value' || k === 'checked') && !('onChange' in A) && ['input', 'textarea', 'select'].includes(n.name)) k = k === 'value' ? 'defaultValue' : 'defaultChecked';
    const w = whole(val);
    out.push(w ? `${k}={${path(w, scope)}}` : hasHole(val) ? `${k}={${interp(val, scope)}}` : `${k}=${JSON.stringify(val)}`);
  }
  if (cls.length) out.push(`className="${cls.join(' ')}"`);
  const open = `<${n.name}${out.length ? ' ' + out.join(' ') : ''}`;
  return VOID.has(n.name) ? `${open} />` : `${open}>${kids()}</${n.name}>`;
}

const body = root.kids.map((k) => gen(k, [], 1)).join('');
const pseudoCss = pseudo.map((p, i) => `.dc-${p.kind}${i}:${p.kind}{${p.decl.split(';').filter((x) => x.trim()).map((x) => `${x.trim()} !important`).join(';')}}`).join('\n');
mkdirSync(outDir, { recursive: true });
writeFileSync(join(outDir, `${name}Template.jsx`), `// GENERATED from ${input} by tools/convert-dc.mjs. Safe to edit by hand.\nimport React from 'react';\nconst S = (x) => (x === undefined || x === null || x === false ? '' : x);\nexport function ${name}Template(v) {\n  return (<>${body}</>);\n}\n`);
writeFileSync(join(outDir, `${name}.jsx`), `// Logic class ported verbatim from ${input}.\n// Only change: \`extends DCLogic\` -> \`extends React.Component\` plus render().\nimport React from 'react';\nimport { ${name}Template } from './${name}Template.jsx';\n${logic.replace(/class Component extends DCLogic \{/, `export default class ${name} extends React.Component {\n  render() { return ${name}Template(this.renderVals()); }`)}\n`);
writeFileSync(join(outDir, `${name}.css`), `${css}\n/* pseudo-state classes generated from style-hover / style-focus */\n${pseudoCss}\n`);
console.log(`Converted ${input} -> ${outDir} (${pseudo.length} pseudo-state classes)`);
