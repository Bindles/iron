#!/usr/bin/env bun
// Check the agent2agent handoff board: message and note headers, receipts,
// BOARD.md links, columns and Kanban dependencies.

import { readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const root = dirname(fileURLToPath(import.meta.url));
const errors = [];
const fail = (message) => errors.push(message);

const MESSAGE_TYPES = ["message", "ask", "task", "status", "directive"];
const PRIORITIES = ["low", "normal", "high", "urgent"];
const COLUMNS = ["Ready", "In progress", "Blocked", "Backlog", "Done"];

function parseDoc(path) {
  const text = readFileSync(path, "utf8").replace(/\r\n/g, "\n");
  if (!text.startsWith("---\n")) {
    fail(`${relative(root, path)}: missing leading front matter`);
    return { meta: {}, body: text };
  }
  const end = text.indexOf("\n---", 4);
  if (end === -1) {
    fail(`${relative(root, path)}: unterminated front matter`);
    return { meta: {}, body: text };
  }
  const meta = {};
  for (const line of text.slice(4, end).split("\n")) {
    if (!line.trim()) continue;
    const split = line.indexOf(":");
    if (split === -1) {
      fail(`${relative(root, path)}: bad header line: ${line}`);
      continue;
    }
    meta[line.slice(0, split).trim()] = line.slice(split + 1).trim();
  }
  return { meta, body: text.slice(end + 4).replace(/^\n+/, "") };
}

function markdownFiles(directory) {
  if (!statSync(directory, { throwIfNoEntry: false })?.isDirectory()) return [];
  const found = [];
  for (const entry of readdirSync(directory, { withFileTypes: true })) {
    const full = join(directory, entry.name);
    if (entry.isDirectory()) found.push(...markdownFiles(full));
    else if (entry.isFile() && entry.name.endsWith(".md")) found.push(full);
  }
  return found.sort();
}

const relPosix = (path) => relative(root, path).replace(/\\/g, "/");

// Messages: task cards have a "- Card:" line and "- Depends on:" line.
// Other messages (blockers, asks, replies) must carry "reply_to".
const messages = [];
const byId = new Map();
for (const path of markdownFiles(join(root, "messages"))) {
  const { meta, body } = parseDoc(path);
  const label = relPosix(path);
  const rel = label.split("/");
  if (rel.length !== 3 || !/^\d{4}-\d{2}$/.test(rel[1])) {
    fail(`${label}: expected messages/YYYY-MM/<id>-<from>-to-<to>.md`);
  }
  for (const field of ["id", "from", "to", "date"]) {
    if (!meta[field]) fail(`${label}: missing ${field}`);
  }
  const type = meta.type || "message";
  if (!MESSAGE_TYPES.includes(type)) fail(`${label}: bad type ${type}`);
  const priority = meta.priority || "normal";
  if (!PRIORITIES.includes(priority)) fail(`${label}: bad priority ${priority}`);
  if (meta.subject && meta.subject.length > 200) {
    fail(`${label}: subject must be at most 200 characters`);
  }
  if (type === "task" && !meta.subject) fail(`${label}: task needs a subject`);
  if (meta.id && !/^\d{8}T\d{6}\.\d{6}Z-[0-9a-f]{4}$/.test(meta.id)) {
    fail(`${label}: id must be YYYYMMDDTHHMMSS.ffffffZ-xxxx`);
  }
  const expected = `${meta.id}-${meta.from}-to-${meta.to}.md`;
  if (rel[2] !== expected) fail(`${label}: file name must be ${expected}`);
  if (meta.date && !meta.date.startsWith(rel[1])) {
    fail(`${label}: date ${meta.date} does not match folder ${rel[1]}`);
  }
  if (byId.has(meta.id)) fail(`${label}: duplicate message id ${meta.id}`);
  const card = body.match(/^- Card: (\S+)/m)?.[1] ?? null;
  const dependsLine = body.match(/^- Depends on: (.+)$/m)?.[1]?.trim();
  const deps =
    card && dependsLine && dependsLine !== "none"
      ? dependsLine.split(/[\s,]+/).filter(Boolean)
      : [];
  if (card && dependsLine === undefined) {
    fail(`${label}: card needs a "- Depends on:" line`);
  }
  if (!card && !meta.reply_to) {
    fail(`${label}: non-card message needs reply_to`);
  }
  const entry = { meta, body, label, card, deps };
  messages.push(entry);
  if (meta.id) byId.set(meta.id, entry);
}
if (messages.length === 0) fail("messages/: no messages found");

for (const message of messages) {
  if (message.meta.reply_to && !byId.has(message.meta.reply_to)) {
    fail(`${message.label}: reply_to ${message.meta.reply_to} does not exist`);
  }
}

const cardByCard = new Map();
for (const message of messages) {
  if (!message.card) continue;
  if (cardByCard.has(message.card)) fail(`duplicate card ${message.card}`);
  cardByCard.set(message.card, message);
}

// Notes.
for (const notePath of markdownFiles(join(root, "notes"))) {
  const { meta } = parseDoc(notePath);
  const label = relPosix(notePath);
  for (const field of ["key", "author", "updated"]) {
    if (!meta[field]) fail(`${label}: missing ${field}`);
  }
  const name = label.split("/").pop().replace(/\.md$/, "");
  if (meta.key !== name) fail(`${label}: key must match file name ${name}`);
}

// Receipts are keyed by the full message id, as in agent2agent.
const receiptsByMessage = new Map();
const receiptAgents = new Set();
for (const path of markdownFiles(join(root, "receipts"))) {
  const rel = relPosix(path).split("/");
  if (rel.length < 3) continue; // receipts/README.md
  const label = rel.join("/");
  if (rel.length !== 3) {
    fail(`${label}: expected receipts/<message-id>/<agent>.md`);
    continue;
  }
  const { meta } = parseDoc(path);
  for (const field of ["message", "agent", "kind", "date"]) {
    if (!meta[field]) fail(`${label}: missing ${field}`);
  }
  if (!["ack", "done"].includes(meta.kind)) {
    fail(`${label}: kind must be ack or done`);
  }
  if (!byId.has(meta.message)) fail(`${label}: unknown message ${meta.message}`);
  if (rel[1] !== meta.message) fail(`${label}: folder must match message id`);
  if (rel[2] !== `${meta.agent}.md`) fail(`${label}: file must match agent name`);
  receiptAgents.add(meta.agent);
  if (!receiptsByMessage.has(meta.message)) {
    receiptsByMessage.set(meta.message, new Set());
  }
  receiptsByMessage.get(meta.message).add(meta.kind);
}

// BOARD.md: every column has the same four cells:
// | Card | Message | Depends on | Details |
const board = readFileSync(join(root, "BOARD.md"), "utf8").replace(/\r\n/g, "\n");
const columns = Object.fromEntries(COLUMNS.map((name) => [name, []]));
const headings = new Set();
let column = null;
for (const line of board.split("\n")) {
  const heading = line.match(/^## (.+)$/);
  if (heading) {
    column = heading[1].trim();
    headings.add(column);
    if (!COLUMNS.includes(column)) fail(`BOARD.md: unknown column ${column}`);
    continue;
  }
  if (!column || !line.trim().startsWith("|")) continue;
  const cells = line.trim().replace(/^\||\|$/g, "").split("|").map((cell) => cell.trim());
  if (
    cells.length === 0 ||
    cells[0] === "Card" ||
    cells[0] === "—" ||
    /^-+$/.test(cells[0])
  ) {
    continue;
  }
  if (!COLUMNS.includes(column)) continue;
  if (cells.length !== 4) {
    fail(`BOARD.md: row for ${cells[0]} must have 4 cells`);
    continue;
  }
  const [card, messageCell, depsCell, details] = cells;
  if (!/^CS3-[A-Z]\d+$/.test(card)) {
    fail(`BOARD.md: bad card id ${card}`);
    continue;
  }
  const link = messageCell.match(/^\[[^\]]+\]\((messages\/[^)]+)\)$/)?.[1];
  if (!link) fail(`BOARD.md: ${card} must link its message`);
  const deps = depsCell === "none" ? [] : depsCell.split(/[\s,]+/).filter(Boolean);
  columns[column].push({ card, link, deps, details, column });
}

for (const name of COLUMNS) {
  if (!headings.has(name)) fail(`BOARD.md: missing column ${name}`);
}

const rowByCard = new Map();
for (const name of COLUMNS) {
  for (const row of columns[name]) {
    if (rowByCard.has(row.card)) {
      fail(`BOARD.md: ${row.card} appears more than once`);
    }
    rowByCard.set(row.card, row);
  }
}

const allCards = new Set([...cardByCard.keys(), ...rowByCard.keys()]);
for (const card of allCards) {
  const message = cardByCard.get(card);
  const row = rowByCard.get(card);
  if (!message) {
    fail(`BOARD.md: ${card} has no message card`);
    continue;
  }
  if (!row) {
    fail(`BOARD.md: ${card} is missing from the board`);
    continue;
  }
  if (row.link !== message.label) {
    fail(`BOARD.md: ${card} must link ${message.label}`);
  }
  if ([...row.deps].sort().join(",") !== [...message.deps].sort().join(",")) {
    fail(
      `BOARD.md: ${card} dependencies [${row.deps.join(", ")}] do not match card [${message.deps.join(", ")}]`,
    );
  }
}

const doneCards = new Set(columns.Done.map((row) => row.card));
for (const name of COLUMNS) {
  for (const row of columns[name]) {
    for (const dep of row.deps) {
      if (dep === row.card) fail(`${row.card}: depends on itself`);
      if (!cardByCard.has(dep)) fail(`${row.card}: unknown dependency ${dep}`);
    }
    if (["Ready", "In progress", "Done"].includes(name)) {
      for (const dep of row.deps) {
        if (!doneCards.has(dep)) {
          fail(`${row.card} in ${name} requires dependency ${dep} in Done`);
        }
      }
    }
    const message = cardByCard.get(row.card);
    if (!message) continue;
    const kinds = receiptsByMessage.get(message.meta.id) ?? new Set();
    if (name === "In progress" && kinds.size === 0) {
      fail(`${row.card}: In progress needs an ack or done receipt`);
    }
    if (name === "Done" && !kinds.has("done")) {
      fail(`${row.card}: Done needs a done receipt`);
    }
  }
}

// Dependency graph must be acyclic.
const visiting = new Set();
const visited = new Set();
function visit(card, trail) {
  if (visited.has(card)) return;
  if (visiting.has(card)) {
    fail(`dependency cycle: ${[...trail, card].join(" -> ")}`);
    return;
  }
  visiting.add(card);
  for (const dep of rowByCard.get(card)?.deps ?? []) {
    if (rowByCard.has(dep)) visit(dep, [...trail, card]);
  }
  visiting.delete(card);
  visited.add(card);
}
for (const card of rowByCard.keys()) visit(card, []);

if (errors.length > 0) {
  for (const error of errors) console.error(`fail: ${error}`);
  process.exit(1);
}
const counts = COLUMNS.map((name) => `${name} ${columns[name].length}`).join(", ");
console.log(
  `ok: ${cardByCard.size} cards, ${messages.length} messages, ${receiptAgents.size} receipt agent(s); ${counts}`,
);
