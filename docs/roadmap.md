# Flowless roadmap

The next two priorities proposed for Flowless are **numeric prefixes and
marks** for navigation, and **HTML, SQL, JSON5, and JSONC** for pretty
printing. The order is open for discussion.

## Navigation and preferences

| Proposal | What it would let you do |
| --- | --- |
| Numeric prefixes | Move 20 rows with `20j`, go back five screens with `5b`, or jump to line 100 with `100g`. |
| Marks and position history | Save a reading position and jump back after a search or a trip to the end of a file. |
| Optional line numbers | Show line numbers alongside text, keeping wrapped continuations associated with their line. |
| Configuration file | Save pane count, wrapping, indentation, CSV and TSV header detection, and search case sensitivity across sessions. |
| Horizontal mouse scrolling | Pan across wide tables by field and across unwrapped text by character column. |

Line jumps and line numbers should follow the status bar’s logical line
count. Count each wrapped line once. In pretty mode, count formatted lines
and include a table header only once, even when it appears in every pane.
Thus `100g` should jump to logical line 100, while `20j` should move down
20 display rows. Marks should lead back to the same text after resizing
or changing the pane count.

## Pretty-printing candidates

The first four candidates should support `-p` for automatic detection,
`-f` or `--format` for explicit selection, and `P` to toggle pretty mode.
Keep the two-space default and honor `--indent` where applicable.

| Format | Proposed behavior |
| --- | --- |
| HTML | Indent nested elements while preserving whitespace in elements such as `pre` and `textarea`. |
| SQL | Put major clauses on separate lines and indent nested queries. Preserve quoted strings and comments. |
| JSON5 | Indent objects and arrays while retaining comments, unquoted keys, and single-quoted strings. |
| JSONC | Format JSON with comments, keeping each comment near the value it describes. |

Other candidates address different reading tasks.

| Format | Proposed behavior |
| --- | --- |
| INI | Align assignments within sections and add consistent spacing between sections. |
| Logfmt | Align key-value pairs across log records so changes are easy to spot. |
| HTTP | Separate headers from the body and pretty-print recognized body formats such as JSON. |
| Markdown | Render headings, lists, tables, and fenced code blocks. Decide whether this belongs in a separate reading mode and what selecting rendered text should copy. |

## Large files and reliability

- **Line navigation in large files.** How should line jumps work when the
  status bar shows bytes? Explore building a line index as the reader
  browses, so opening a file stays fast. Decide how to handle jumps beyond
  the indexed region and how to track formatted lines in pretty mode.
- **Search across read boundaries.** Matches spanning more than 64 KiB on
  a single long line can be missed. Test forward and backward searches
  that start on one side of a read boundary and finish on the other.
- **Larger formatted documents.** TOML, YAML, and XML currently open as
  raw text above 2 MiB. Investigate which formats can support jumping and
  paging without reading the entire document first.
- **Display latency and memory.** Investigate the occasional startup spikes
  recorded in the [architecture review](architecture.md#release-measurements).
  Measure peak memory alongside first-frame and paging latency on large
  files and streams. Compare cold starts with repeated runs.
- **Table layout.** If another format needs to realign previously loaded
  rows, use that second case to decide which responsibilities to share
  between the pager and formatters. Logfmt could be one such case.
