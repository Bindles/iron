// Read-only queue derived from KANBAN.md. Run with Node from any directory.
import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';

const board = readFileSync(new URL('./KANBAN.md', import.meta.url), 'utf8');
const counts = { Waiting: 0, Ready: 0, Active: 0, Review: 0, Blocked: 0, Done: 0 };
const cards = new Map();
for (const line of board.split(/\r?\n/).filter(row => /^\|\s*P\d/.test(row))) {
  const fields = line.split('|').slice(1, -1).map(s => s.trim());
  assert(fields.length === 8 && fields.every(Boolean), 'Invalid row: ' + line);
  const [id, state, owner, deps, title, paths, acceptance, proof] = fields;
  assert(/^P\d{2,}$/.test(id) && !cards.has(id), 'Invalid or duplicate ID ' + id);
  assert(Object.hasOwn(counts, state), id + ' unknown lane ' + state);
  if (!['Waiting', 'Ready'].includes(state)) assert(proof !== '—', id + ' missing proof or work note');
  counts[state]++;
  const needs = deps === '—' ? [] : deps.split(/,\s*/);
  cards.set(id, { id, state, owner, needs, title, paths, acceptance, proof });
}
for (let n = 1; n <= 60; n++) {
  const id = 'P' + String(n).padStart(2, '0');
  assert(cards.has(id), 'Missing ' + id);
}
const visited = new Set();
const visiting = new Set();
function visit(id) {
  if (visited.has(id)) return;
  assert(cards.has(id), 'Unknown dependency ' + id);
  assert(!visiting.has(id), 'Dependency cycle at ' + id);
  visiting.add(id);
  const { needs, state } = cards.get(id);
  for (const dep of needs) {
    visit(dep);
    if (!['Waiting', 'Blocked'].includes(state)) {
      assert(cards.get(dep).state === 'Done', id + ' still needs ' + dep);
    }
  }
  visiting.delete(id);
  visited.add(id);
}
for (const id of cards.keys()) visit(id);
const all = [...cards.values()];
const ready = all.filter(c => c.state === 'Ready');
const eligible = all.filter(c => c.state === 'Waiting' && c.needs.every(id => cards.get(id).state === 'Done'));
if (process.argv.includes('--json')) {
  console.log(JSON.stringify({ counts, ready, eligible, cards: all }, null, 2));
} else {
  console.table(counts);
  for (const c of [...ready, ...eligible]) {
    console.log(c.state === 'Ready' ? 'Ready' : 'Eligible', c.id, c.owner, c.title);
  }
}
