import { expect, test } from "bun:test";
import { lintMarkdown } from "./markdown-lint.mjs";

test("literal escapes in prose are flagged and code is allowed", () => {
  const source = [
    "This line has a literal \\n escape.",
    'This line has a literal \\" quote escape.',
    "This line has a literal \\t and \\r escape.",
    "This line has a literal \\b, \\f and \\u escape.",
    "This line has a literal \\\\ backslash escape.",
    "Inline code `\\n` and `\\\"` are allowed.",
    "Double-backtick code ``\\n`` and ```\\t``` are allowed.",
    "```",
    "Inside a fence \\n and \\\" are allowed.",
    "```",
    "~~~",
    "Inside a tilde fence \\t is allowed.",
    "~~~",
    "Clean prose stays clean.",
  ].join("\n");
  const problems = lintMarkdown(source, "example.md");
  expect(problems.map((problem) => problem.split(":")[1])).toEqual(["1", "2", "3", "4", "5"]);
  expect(problems[0]).toContain("literal escape in prose");
});

test("code fences must balance for backticks and tildes", () => {
  expect(lintMarkdown("```sh\necho ok\n```\n", "ok.md")).toEqual([]);
  expect(lintMarkdown("~~~\ncode\n~~~\n", "ok.md")).toEqual([]);
  expect(lintMarkdown("```sh\nnever closed\n", "open.md")).toEqual([
    "open.md:1: a code fence is not closed",
  ]);
  expect(lintMarkdown("~~~\nnever closed\n", "open.md")).toEqual([
    "open.md:1: a code fence is not closed",
  ]);
  // A shorter marker inside a longer fence does not close it.
  expect(lintMarkdown("````\n```\n````\n", "nested.md")).toEqual([]);
  expect(lintMarkdown("````\n```\n", "nested.md")).toEqual([
    "nested.md:1: a code fence is not closed",
  ]);
  // Blockquote fences balance and unclosed ones are caught.
  expect(lintMarkdown("> ```sh\n> echo ok\n> ```\n", "quote.md")).toEqual([]);
  expect(lintMarkdown("> ```\n> open only\n", "quote.md")).toEqual([
    "quote.md:1: a code fence is not closed",
  ]);
});
