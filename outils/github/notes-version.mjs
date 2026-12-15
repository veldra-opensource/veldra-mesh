// "What changed" block for a GitHub release, taken from CHANGELOG.md: the
// French lines then the English ones, grouped by section ("Nouveautés · New",
// "Corrections · Fixes"). The "Projet · Project" section (CI, tooling) is
// left out: release notes are for users.
//
//   node outils/github/notes-version.mjs v0.3.17 > notes.md
//   node outils/github/notes-version.mjs latest > notes.md   (newest version)
//
// Prints nothing when the version has no section, so the release still goes
// out with its install instructions.
import { readFileSync } from 'node:fs';

const wanted = process.argv[2] || 'latest';
const text = readFileSync(new URL('../../CHANGELOG.md', import.meta.url), 'utf8');

// Version sections: "## v0.3.17 · 2026-12-14".
const sections = [];
let current = null;
let heading = null;
for (const line of text.split(/\r?\n/)) {
  const v = line.match(/^## (v\d+\.\d+\.\d+)\b/);
  if (v) {
    current = { version: v[1], groups: [] };
    sections.push(current);
    heading = null;
    continue;
  }
  if (line.startsWith('## ')) { current = null; continue; }
  if (!current) continue;
  const h = line.match(/^### (.+?) · (.+)$/);
  if (h) {
    heading = { fr: h[1].trim(), en: h[2].trim(), fr_lines: [], en_lines: [] };
    current.groups.push(heading);
    continue;
  }
  if (!heading) continue;
  const fr = line.match(/^- 🇫🇷 (.+)$/u);
  const en = line.match(/^- 🇬🇧 (.+)$/u);
  if (fr) heading.fr_lines.push(fr[1]);
  if (en) heading.en_lines.push(en[1]);
}

const section = wanted === 'latest'
  ? sections[0]
  : sections.find((s) => s.version === wanted);
if (!section) process.exit(0);

const groups = section.groups.filter((g) => !/^Projet$/i.test(g.fr));
if (!groups.some((g) => g.fr_lines.length || g.en_lines.length)) process.exit(0);

// Issue numbers become links: (#223) → (#223), GitHub links them by itself.
const out = [];
out.push('## Ce qui change dans cette version', '');
for (const g of groups) {
  if (!g.fr_lines.length) continue;
  out.push(`**${g.fr}**`, '');
  for (const l of g.fr_lines) out.push(`- ${l}`);
  out.push('');
}
out.push('## 🇬🇧 What changed in this version', '');
for (const g of groups) {
  if (!g.en_lines.length) continue;
  out.push(`**${g.en}**`, '');
  for (const l of g.en_lines) out.push(`- ${l}`);
  out.push('');
}
out.push('---', '');
process.stdout.write(out.join('\n'));
