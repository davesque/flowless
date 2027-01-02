# Flowless user guide

[Quick start](../README.md#quick-start) · [Key bindings](#key-bindings) · [Search](#search) · [Pretty-printing](#pretty-print-files-and-pipes) · [Large files](#browse-large-files)

## Panes and layout

Flowless picks the pane count automatically when you open a file. It
keeps that count as you scroll, jump, and search. Resizing the terminal
adjusts the count using the same target width. Short inputs use fewer
panes, and growing streams can fill more panes as text arrives.

Flowless uses the 90th percentile of nonempty line widths in the initial
sample, with a minimum of 60 and a maximum of 100 terminal cells.

Use `-n 3` or `--panes 3` to request three panes. The older `--columns`
and `-c` options still work. Long lines wrap to the pane width.
For small inputs, `lines 1–8/100` means lines 1 through 8 of 100 are
visible. A wrapped line counts once. Pretty mode counts formatted lines,
including a table header once. Scrolling still moves by display row.

To change the layout while reading, type `:panes 3` and press Enter.
Use `:panes auto` to fit panes to the currently loaded text and resume
automatic sizing. This takes a fresh sample even if auto mode is already
active. Tab completes `:p` to `:panes ` and `:panes a` to `:panes auto`.
The setting lasts until you quit.

## Key bindings

| Keys | Action |
| --- | --- |
| `j`, Down, Enter | Forward one row |
| `k`, Up | Back one row |
| `e` / `y` | Forward / back five rows |
| `J` / `K` | Forward / back one row, even past the file edges |
| `E` / `Y` | Forward / back five rows, even past the file edges |
| `h` / `l` | Back / forward one pane |
| Left / Right | With wrapping off, pan one field in a table or half a pane in other views |
| `0` / `$` | With wrapping off, pan to the start or end of the widest visible line |
| `S` | Toggle line wrapping and reset horizontal position |
| `/` / `?` | Search forward / backward |
| `n` / `N` | Repeat the search in the same / opposite direction |
| `:h`, `:help`, F1 | Open help. Scroll with `j` and `k`, then close with `q`, Esc, Ctrl+C, or F1 |
| `d` / `u` | Forward / back half a screen |
| `f`, Space, Page Down / `b`, Page Up | Forward / back a full screen |
| `g`, Home / `G`, End | Start / end |
| `[` / `]` | Previous / next file header in a Git diff |
| `P` | Toggle pretty-printing |
| `H` | Toggle header detection in pretty-printed CSV and TSV tables |
| `F` | Jump to the end and follow new lines |
| Ctrl+C, Ctrl+X, Esc | Stop following and stay in the pager |
| `q`, `Q` | Quit while browsing |

## Search

Type `/` for a forward search or `?` for a backward search, enter a pattern,
and press Enter. Try `/\cerror` to find “error” in any case or `?\bTODO\b`
to find a previous whole-word match. Flowless uses Rust regular expressions.
Lookaround and backreferences are unavailable.

Searches are case-sensitive by default. Start Flowless with `-i`
(`--ignore-case`) to ignore case unless the pattern contains an uppercase
letter. Use `-I` (`--IGNORE-CASE`) to ignore case even with uppercase letters.

For one search, put `\c` anywhere in the pattern to ignore case or `\C` to
match case exactly. For example, `/error\c` also finds `ERROR`, while
`/\CError` finds only `Error` even with `-I`. The last override wins.
Repeats keep that choice. Inline regex flags such as `(?i)` still work.

Search starts at the first visible row for `/` and the last visible row for
`?`. Matches appear in gold with the current match in bold orange. Press
`n` to continue or `N` to go the other way. The status bar tells you when
the search wraps. While browsing, press Esc or Ctrl+H to clear the
highlights. You can still press `n` or `N` to resume.

Search covers the current view of the document, including pages outside the
viewport. In pretty mode, patterns match the formatted text. A match can span
wrapped rows within a line. Matches that span more than 64 KiB on a very
long line can be missed. Patterns cannot cross a line break.

| Prompt keys | Action |
| --- | --- |
| Enter | Search, using the previous pattern if the prompt is empty |
| Esc, Ctrl+C | Cancel the prompt or interrupt a running search |
| Backspace | Delete the previous character or cancel an empty prompt |
| Left / Right | Move the cursor |
| Home / End, Ctrl+A / Ctrl+E | Move to the start / end |
| Ctrl+U / Ctrl+W | Delete to the start / delete the previous word |
| Up / Down | Browse the last 100 patterns from this session |

## Select and scroll with the mouse

Drag with the left mouse button to highlight code without changing your
clipboard. Partial lines highlight just the selected characters. Select a
whole line to extend the highlight to the edge of the pane. Highlights
stay with the text as you scroll. Left-click to clear them.

Right-click the highlight and choose **Copy**, or press `c` directly.
Press Esc or click outside the menu to dismiss it. Only the text you drag
over gets copied, in pane order. Copies keep tabs and original line breaks
and omit soft wraps, pane dividers, colors, and `~` markers.

In pretty-printed CSV and TSV tables, Copy uses the original delimiters
and line breaks. Select a complete field to include its surrounding quotes,
or part of a field to copy just that portion of the source. Alignment
spaces stay out of the clipboard.

Flowless uses `pbcopy` on macOS, `clip.exe` on Windows, `wl-copy` on
Wayland, and `xclip` on X11. The status bar shows whether the copy succeeded.

Each wheel step scrolls one display row, even past either end of the file.
Scrolling pauses follow mode.

## Position code near the start or end

Press `G` then `E` to leave up to five extra rows below the file, or `g`
then `Y` to leave space above it. Use `J` and `K` or the mouse wheel to
adjust the position one row at a time. At least one row of text stays
visible. Each `~` marks a row outside the file and does not count toward
the line count.

Ordinary movement keys stop at the file edges. Press `g` or `G` to return
to the usual first or last screen.

## Follow a log

```bash
flowless -F server.log
tail -f server.log | flowless --follow
```

Press `F` while reading to follow the latest output. You can also start
with `+F`. The green FOLLOW indicator stays on as the last pane fills.
Press Ctrl+C to pause, scroll back, then press `F` to catch up.

Flowless follows the open file, including when it shrinks. For logs
that rotate to a new file, use `tail -F server.log | flowless -F`.
Piped input continues to accumulate while you browse. Large streams use
a temporary file for scrollback until you quit.

## Long lines

Long lines wrap by default. Press `S` to turn wrapping off, or start with
`flowless -S` or `flowless --chop-long-lines`. Each line now occupies one
row. Press Left or Right to pan, `0` for the start, or `$` for the end.
Press `S` again to wrap the text. The pan keys have no effect while wrapping
is on.

## Pretty-print files and pipes

Use `-p` or `--pretty` to format a file by extension. Press `P` to switch
between the formatted view and the original text. Flowless uses two spaces
per indentation level. For tables, the same setting controls the minimum
gap between table columns. Use `--indent N` to choose 1 to 16 spaces.

```bash
flowless -p Cargo.toml
flowless -p --indent 4 config.yaml
flowless -p report.xml
flowless -p data.csv
printf 'city\tcount\nKyoto\t42\n' | flowless --format tsv
printf '%s\n' '{"id":1}' '{"id":2}' | flowless --jsonl
```

Use `-f` or `--format` to select a format and start in pretty mode.
For piped input, `-l` also selects the matching formatter when one is
available. Use `-p` to start with it enabled, or press `P` while reading.

```sh
flowless --list-languages | flowless -l tsv  # Start raw, then press P
flowless --list-languages | flowless -f tsv  # Start with an aligned table
```

An explicit `-f` or `--jsonl` takes precedence. For named files, the
extension selects the formatter even when you use `-l` for highlighting.
The default is JSON when no format matches.

| Format | What you see |
| --- | --- |
| `csv`, `tsv` | Aligned text columns. Quoted delimiters stay in their fields. Embedded newlines and tabs appear as `\n` and `\t`. |
| `toml` | Consistent spacing and indented multiline arrays, with comments preserved. |
| `yaml`, `yml` | Indented mappings and sequences with comments preserved. |
| `xml` | Indented elements. Mixed text, CDATA, and `xml:space="preserve"` stay intact. |
| `json` | Indented objects and arrays with original key order, duplicate keys, escapes, and number spelling. |
| `jsonl`, `ndjson` | Each line formatted independently. Malformed records stay visible. |

### CSV and TSV tables

![A departure board with 36 records flowing down three panes and a pinned header in each](departures.png)

CSV and TSV tables start with wrapping off each time you enter pretty mode.
Use Left and Right to pan by field or press `S` to wrap long rows. Press
`P` to return to the original text with its previous wrapping setting.

CSV and TSV tables show likely headers in bold cyan and booleans in blue.
A first row of nonempty text labels is treated as a header when more
rows follow. Use `--no-header` to treat the first row as data and let it
scroll with the rest of the table. Press `H` in pretty mode to switch
header detection on or off for the current session.

Numeric columns align to the right, including decimals,
negative values, and scientific notation. Empty cells do not affect
alignment. Mixed columns and zero-padded IDs stay left-aligned.

Each pane shows the header above a thin gray line from the start. Press
`j` or `k` to scroll the data one row at a time. The labels move with the
table when you pan left or right. On short screens the separator disappears
first. If the header leaves no room for data, it scrolls with the table.

Select all or part of the header in any pane, even when scrolled past
the start of the table. If the selection starts in a header and continues
into data, the selected header text appears once at the top of the copy.
Dragging in reverse gives the same result. Separators and headers after
the first selected data row are skipped.

### JSON and JSON Lines

For single JSON documents up to 256 KiB, incomplete or invalid input and
nesting beyond 128 levels stay in their original form. The `--jsonl`
shortcut is equivalent to `--format jsonl`.

## Browse large files

Open a large file directly for fast startup and seeking. Press `G` to jump
to the end, `g` to return to the start, or `F` to follow new records.

```bash
flowless application.log
flowless -p huge.json
flowless -F -p events.jsonl
```

Flowless pages through large files in a moving window. The threshold is
256 KiB for most files. TOML, YAML, and XML use a whole-document formatter
up to 2 MiB. Larger files in those formats open in their original layout.
The status bar shows a byte range and the total input size, such as
`bytes 1–240/524288`. On a single
oversized line of raw JSON, the range follows the visible text. For other
views it can include nearby text.
A selection clears when one of its endpoints leaves the cache.

For a JSON document stored on one line, try these three views.

- With wrapping on, press `G` to see the closing brace or bracket. Press
  `b` to read the preceding screen.
- With wrapping off, the file occupies one row. Both `g` and `G` stay on
  that row. Press `$` to see the last character and `0` to return to the
  first. Opening this view can take longer while Flowless finds line endings.
- Press `P` to pretty-print. Each formatted line wraps or clips according
  to the current setting.

Large JSON documents starting with `{` or `[` are formatted as you browse.
Flowless assumes the document is well formed, so malformed input can show
incorrect indentation. JSON Lines
records larger than 64 KiB may appear as unformatted fragments. Multiline
syntax colors can restart at block boundaries.

Large CSV and TSV files share one column layout across pages. Columns can
widen as you encounter longer values. A numeric column switches to left
alignment if it turns out to contain text. Records over 64 KiB can appear
as fragments.
Redirecting a table to a file or pipe aligns columns across the whole
input and produces a plain-text table.

Large pipes use a temporary file for scrollback. Allow disk space for
the full stream. Closing Flowless releases the file.

For large patches, use `--diff` if the first `diff --git` header appears
after the first 8 KiB. Word comparisons stop
at block boundaries. After a jump, code colors may be missing until the
next file header if the previous one is more than 64 KiB away.

## Syntax highlighting

Open a file with `flowless main.rs` or `flowless Cargo.toml` to see
syntax colors. Flowless checks the file name and extension, then tries
the first line if the name is unfamiliar. It uses your terminal’s palette.

Pipes keep their original colors by default. Use `--detect-syntax` to
look for first-line clues such as a shebang, `fn main(`, or a JSON
object with a quoted key. For short snippets or pretty-printed JSON
that starts with just `{`, choose the language yourself.

```bash
cat script | flowless --detect-syntax
git show HEAD:main.rs | flowless -l rust
flowless --language json response.txt
flowless --list-languages | flowless -f tsv
```

`-l` accepts a language name or extension and replaces incoming colors.
It takes precedence over file names and Git patch detection. Use `-R`
to skip automatic highlighting and keep the original colors. Lines
longer than 16 KiB are displayed without source highlighting.

## Colors and Git patches

Pipe `git diff` or `git log -p` into Flowless to see added lines in green
and removed lines in red. Both sides keep their signs and syntax colors.
A stronger background marks changed words in paired lines. Very long
lines and large change blocks may show only line-level highlighting.

Use `git diff --color-words | flowless` to see edits inline, including
changes in rewrapped paragraphs. With Git’s default red and green colors,
Flowless marks removed words with a red background and added words with
a green background. You keep syntax colors and file navigation.
For visible `[-removed-]` and `{+added+}` markers alongside the colors,
use `git diff --color=always --word-diff=plain | flowless`.
Flowless shows one pair of markers when an addition or deletion continues
directly onto the next line. Blank lines and unchanged text separate edits.

Each `diff --git` header has a blue-gray background. Press `]` to bring the
next header to the top of the leftmost pane. Press `[` to jump to the
nearest header above the top row. From inside a file, that takes you to
its header. Press `[` again for the previous file. These jumps stop at
either end and keep your search pattern.

Flowless detects Git patches automatically. It preserves existing ANSI
colors in other input unless you explicitly replace or remove them.

- `git diff --color=always | flowless -R` keeps Git’s colors.
  You can also use `--preserve-color`.
- `flowless --diff changes.patch` highlights a unified diff even without a
  Git header, replacing existing colors.
- `flowless --no-color` removes input colors and shows a monochrome pager.

Redirecting output to a file or pipe preserves the original bytes by
default. Use `--no-color` to strip ANSI escapes. Redirected JSON Lines
output is written one record at a time. For a single JSON document, `--pretty`
checks the complete input before writing formatted JSON with a final
newline. Large single-document pipes can use temporary disk space.
