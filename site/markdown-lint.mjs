// Lint the Markdown sources before rendering: code fences must balance, and
// prose outside code must not carry literal escapes left by a string tool.
// Inline code and fenced blocks may show escapes on purpose.

// JSON/C-style escapes a string tool may leave in prose:
// \n \r \t \b \f \u \" and a literal escaped backslash \\.
const ESCAPE_PATTERN = /\\[nrtbfu"\\]/;

// Remove inline code spans from a prose line. A span opens with a run of
// backticks and closes with the next run of the same length; an unmatched run
// stays as prose, as CommonMark says.
function stripInlineCode(line) {
  let out = "";
  let index = 0;
  while (index < line.length) {
    if (line[index] !== "`") {
      out += line[index];
      index += 1;
      continue;
    }
    let run = 0;
    while (line[index + run] === "`") run += 1;
    const marker = "`".repeat(run);
    const close = line.indexOf(marker, index + run);
    if (close === -1) {
      out += line.slice(index, index + run);
      index += run;
      continue;
    }
    index = close + run;
  }
  return out;
}

export function lintMarkdown(source, name) {
  const problems = [];
  const lines = source.replace(/\r\n?/g, "\n").split("\n");
  let fence = null;
  for (let index = 0; index < lines.length; index += 1) {
    const line = lines[index];
    // Fences inside a blockquote start with one or more `>` markers.
    const bare = line.replace(/^\s*(?:>\s*)+/, "");
    if (fence) {
      const close = new RegExp(`^\\s*${fence.char}{${fence.length},}\\s*$`);
      if (close.test(bare)) fence = null;
      continue;
    }
    const open = bare.match(/^\s*(`{3,}|~{3,})/);
    if (open) {
      const marker = open[1];
      fence = { char: marker[0], length: marker.length, line: index + 1 };
      continue;
    }
    const prose = stripInlineCode(line);
    if (ESCAPE_PATTERN.test(prose)) {
      problems.push(
        `${name}:${index + 1}: literal escape in prose: ${line.trim().slice(0, 100)}`,
      );
    }
  }
  if (fence) {
    problems.push(`${name}:${fence.line}: a code fence is not closed`);
  }
  return problems;
}
