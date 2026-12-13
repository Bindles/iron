#!/usr/bin/env bun
// Create one fixture database from the shared schema.
//
//   bun benchmarks/frameworks/fixture/prepare.mjs /absolute/fixture.sqlite3
//
// The harness does the same thing in a temporary directory. This script is for
// the manual setup steps stored in each result.

import { Database } from "bun:sqlite";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const target = process.argv[2];
if (!target) {
  console.error("usage: prepare.mjs <absolute-database-path>");
  process.exit(2);
}

const here = dirname(fileURLToPath(import.meta.url));
const database = new Database(target);
database.exec(readFileSync(join(here, "schema.sql"), "utf8"));
database.exec("PRAGMA wal_checkpoint(TRUNCATE);");
database.close();
console.log(`prepared ${target}`);
