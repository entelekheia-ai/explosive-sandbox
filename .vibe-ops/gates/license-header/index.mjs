// SPDX-License-Identifier: Apache-2.0
//
// license-header — a Rust or C source file that does not open with this repository's SPDX header.
//
// WHY. AGENTS.md ("License rules") requires every `*.rs` and `*.c` file to start with
// `// SPDX-License-Identifier: Apache-2.0`: a source copied out of the repository keeps saying which
// licence it is under, and the release ships the C launchers as sources a user compiles. Nothing checked
// it, so the rule held only as long as every author remembered it.
//
// THE RULE IS THE FIRST LINE, EXACTLY. One line, at the top, with this identifier — AGENTS.md says "a
// one-line SPDX header at the top" and every file followed it when this gate landed. Findings:
//   - no header in the first line at all (a file whose header sits lower down included: "at the top"
//     is the rule, and a header after a doc comment is the shape that drifts);
//   - a first line naming another licence.
// Deliberately allowed, and not findings: any text after the first line, a second mention of SPDX
// further down (prose about licensing), and every file outside the population — the population is the
// ops entry's `paths`, never chosen here.
//
// A finding names the file. It is this repository's own tracked path, already in the tree, so printing
// it discloses nothing and is what a reader needs in order to fix it.
//
// ZERO DEPENDENCIES ON PURPOSE: the CLI re-validates `{ definition, run }` at load time, so importing
// `defineGate` would buy only an earlier error message.

import { readFile } from "node:fs/promises";
import path from "node:path";

const HEADER = "// SPDX-License-Identifier: Apache-2.0";

/** The first line of `file`, or `null` when it is tracked but not on disk (not this gate's finding). */
async function firstLine(repoRoot, file) {
  try {
    const text = await readFile(path.join(repoRoot, file), "utf8");
    return text.split("\n", 1)[0].replace(/\r$/, "");
  } catch {
    return null;
  }
}

export default {
  definition: {
    id: "license-header",
    version: 1,
    summary: "every tracked .rs and .c source opens with the Apache-2.0 SPDX header",
  },

  async run({ repoRoot, files }) {
    if (files.length === 0) {
      return { findings: [], skipped: "no .rs or .c source in this population" };
    }
    const findings = [];
    for (const file of files) {
      const first = await firstLine(repoRoot, file);
      if (first === null || first === HEADER) continue;
      findings.push({
        rule: "license-header",
        file,
        line: 1,
        evidence: first.includes("SPDX-License-Identifier")
          ? `the first line names another licence: "${first}" — this repository's sources are "${HEADER}"`
          : `no SPDX header on the first line — add "${HEADER}" as the file's first line`,
      });
    }
    return { examined: files.length, findings };
  },
};
