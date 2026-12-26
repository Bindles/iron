#!/usr/bin/env bun
// Tests for the agent2agent handoff board and its claim/blocker/finish flow.

import { test } from "bun:test";
import { spawnSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const source = dirname(fileURLToPath(import.meta.url));
const checkScript = join(source, "check.mjs");
const Q1 = "CS3-Q1";
const Q1_ID = "20261221T120101.000000Z-b501";
const Q2 = "CS3-Q2";

function copyBoard() {
  const dir = mkdtempSync(join(tmpdir(), "iron-board-"));
  for (const name of ["messages", "notes", "receipts", "BOARD.md", "check.mjs"]) {
    cpSync(join(source, name), join(dir, name), { recursive: true });
  }
  return dir;
}

function runCheck(dir) {
  return spawnSync("bun", [join(dir, "check.mjs")], { encoding: "utf8" });
}

function moveRow(dir, card, to, details) {
  const path = join(dir, "BOARD.md");
  const lines = readFileSync(path, "utf8").replace(/\r\n/g, "\n").split("\n");
  const index = lines.findIndex((line) => line.startsWith(`| ${card} |`));
  if (index === -1) throw new Error(`card ${card} not found`);
  const cells = lines[index]
    .split("|")
    .slice(1, -1)
    .map((cell) => cell.trim());
  lines.splice(index, 1);
  const target = lines.indexOf(`## ${to}`);
  if (target === -1) throw new Error(`column ${to} not found`);
  const row = `| ${cells[0]} | ${cells[1]} | ${cells[2]} | ${details ?? cells[3]} |`;
  const insertAt = target + 4;
  while (lines[insertAt]?.startsWith("| — |")) lines.splice(insertAt, 1);
  lines.splice(insertAt, 0, row);
  writeFileSync(path, `${lines.join("\n")}\n`);
}

function writeReceipt(dir, messageId, agent, kind, body = "") {
  const path = join(dir, "receipts", messageId, `${agent}.md`);
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(
    path,
    `---\nmessage: ${messageId}\nagent: ${agent}\nkind: ${kind}\ndate: 2026-12-21T12:30:00Z\n---\n\n${body}\n`,
  );
}

function blockerMessage(dir, id) {
  const name = `${id}-next-agent-to-all.md`;
  writeFileSync(
    join(dir, "messages", "2026-12", name),
    `---\nid: ${id}\nfrom: next-agent\nto: all\ndate: 2026-12-21T13:00:00Z\nreply_to: ${Q1_ID}\ntype: status\npriority: normal\nsubject: CS3-Q1 blocked on test\n---\n\nWaiting for a test answer.\n`,
  );
  return name;
}

test("board check and claim/blocker/finish flow pass", () => {
  const tempDirs = [];
  try {
    const clean = spawnSync("bun", [checkScript], { encoding: "utf8" });
    if (clean.status !== 0) throw new Error(`current board fails: ${clean.stderr}`);

    // Claim, blocker and finish flow from AGENTS.md must pass the checker.
    const flow = copyBoard();
    tempDirs.push(flow);
    writeReceipt(flow, Q1_ID, "next-agent", "ack", "Claimed CS3-Q1.");
    moveRow(flow, Q1, "In progress", "next-agent, branch handoff/q1, 2026-12-21");
    let result = runCheck(flow);
    if (result.status !== 0) throw new Error(`claim fails: ${result.stderr}`);

    const blockerId = "20261221T130000.000000Z-c001";
    const blockerFile = blockerMessage(flow, blockerId);
    moveRow(flow, Q1, "Blocked", `Waiting on ${blockerId}`);
    result = runCheck(flow);
    if (result.status !== 0) throw new Error(`blocker fails: ${result.stderr}`);
    if (!blockerFile.endsWith("-next-agent-to-all.md")) throw new Error("bad blocker fixture");

    writeReceipt(flow, Q1_ID, "next-agent", "done", "Tests passed: exit 0.");
    moveRow(flow, Q1, "Done", "next-agent, commit abc123, tests pass");
    moveRow(flow, Q2, "Ready", "Query sorts and OpenAPI");
    result = runCheck(flow);
    if (result.status !== 0) throw new Error(`finish fails: ${result.stderr}`);

    // Empty Ready is valid when no card is ready.
    const emptyReady = copyBoard();
    tempDirs.push(emptyReady);
    moveRow(emptyReady, Q1, "Backlog", "Query filters");
    result = runCheck(emptyReady);
    if (result.status !== 0) throw new Error(`empty Ready fails: ${result.stderr}`);

    // A receipt keyed by card label instead of the full message id is refused.
    const wrongReceipt = copyBoard();
    tempDirs.push(wrongReceipt);
    writeReceipt(wrongReceipt, Q1, "next-agent", "ack", "Claimed CS3-Q1.");
    result = runCheck(wrongReceipt);
    if (result.status === 0) throw new Error("card-label receipt passed");
    if (!result.stderr.includes(`unknown message ${Q1}`)) {
      throw new Error(`unexpected error: ${result.stderr}`);
    }

    // A non-card message without reply_to is refused.
    const noReply = copyBoard();
    tempDirs.push(noReply);
    writeFileSync(
      join(noReply, "messages", "2026-12", "20261221T130001.000000Z-c002-next-agent-to-all.md"),
      "---\nid: 20261221T130001.000000Z-c002\nfrom: next-agent\nto: all\ndate: 2026-12-21T13:00:01Z\ntype: status\npriority: normal\nsubject: stray\n---\n\nStray.\n",
    );
    result = runCheck(noReply);
    if (result.status === 0 || !result.stderr.includes("needs reply_to")) {
      throw new Error(`stray message was not refused: ${result.stderr}`);
    }
  } finally {
    for (const dir of tempDirs) rmSync(dir, { recursive: true, force: true });
  }
});
