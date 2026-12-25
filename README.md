# Flowless

Read a file or command output in side-by-side panes. Text flows down
the leftmost pane and continues at the top of the next. Press `j` once
to advance every pane by one row.

## Try it

Use stable Rust, Cargo, and Make. Git patch highlighting is built in.

```bash
make demo
```

The demo shows 1,000 numbered lines in three panes. Press `q` to quit.
Run `make build` to build the executable, then try a file or a pipe.

```bash
./target/debug/flowless -n 2 src/pager/mod.rs
seq 1 1000 | ./target/debug/flowless -n 3
```

For a Git repository in another directory, run these commands from there.

```bash
git log -p -10 | ~/projects/flowless/target/debug/flowless -n 3
git diff --cached | ~/projects/flowless/target/debug/flowless
```

Flowless picks the pane count automatically. It measures nonempty lines
and targets the width that fits 90% of them, within a range of 60 to 100
terminal cells. It accounts for dividers, avoids empty panes on short
inputs, and adjusts when you resize the terminal.

Use `-n 3` or `--panes 3` to request three panes. The older `--columns`
and `-c` options still work. Long lines wrap to the pane width.
For small inputs the status bar counts display rows,
including wrapped continuations.

To change the layout while reading, type `:panes 3` and press Enter.
Use `:panes auto` to let Flowless adjust the count again as you resize
the terminal. Tab completes `:p` to `:panes ` and `:panes a` to `:panes auto`.
The setting lasts until you quit.

| Keys | Movement |
| --- | --- |
| `j`, Down, Enter | Forward one row |
| `k`, Up | Back one row |
| `e` / `y` | Forward / back five rows |
| `J` / `K` | Forward / back one row, even past the file edges |
| `E` / `Y` | Forward / back five rows, even past the file edges |
| `h` / `l` | Back / forward one pane |
| Left / Right | Pan one data column in pretty-printed CSV and TSV, or half a pane in other views |
| `0` / `$` | Pan all panes to the start or the end of the widest visible line |
| `S` | Toggle line wrapping and reset horizontal position |
| `/` / `?` | Search forward / backward |
| `n` / `N` | Repeat the search in the same / opposite direction |
| `:h`, `:help`, F1 | Open help. Scroll with `j` and `k`, then close with `q` or Esc |
| `d` / `u` | Forward / back half a screen |
| `f`, Space, Page Down / `b`, Page Up | Forward / back a full screen |
| `g`, Home / `G`, End | Start / end |
| `P` | Toggle pretty-printing |
| `F` | Jump to the end and follow new lines |
| Ctrl+C, Ctrl+X, Esc | Stop following and stay in the pager |
| `q` | Quit (Esc and Ctrl+C also quit during normal reading) |

## Search

Type `/` for a forward search or `?` for a backward search, enter a pattern,
and press Enter. Try `/(?i)error` to find “error” in any case or `?\bTODO\b`
to find a previous whole-word match. Flowless uses Rust regular expressions.
Lookaround and backreferences are unavailable.

Search starts at the first visible row for `/` and the last visible row for
`?`. Matches appear in gold with the current match in bold orange. Press
`n` to continue or `N` to go the other way. The status bar tells you when
the search wraps. While browsing, press Esc or Ctrl+H to clear the highlights. You can still
press `n` or `N` to resume.

Search covers the current view of the document, including pages outside the
viewport. In pretty mode, patterns match the formatted text. A match can span
wrapped rows within a line. It cannot cross a line break or a page split inside
an oversized line.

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
the row numbers.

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
Piped input continues to accumulate while you browse. All input stays
in memory until you quit.

## Long lines

Press Right to inspect a long line without wrapping. All panes share
the same horizontal position. Press `S` to return to wrapped text.
Start with wrapping off using `flowless -S` or `flowless --chop-long-lines`.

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

Use `--format` to select a format explicitly and start in pretty mode.
For pipes and unknown extensions, `-p` defaults to JSON.

| Format | What you see |
| --- | --- |
| `csv`, `tsv` | Aligned text columns. Quoted delimiters stay in their fields. Embedded newlines and tabs appear as `\n` and `\t`. |
| `toml` | Consistent spacing and indented multiline arrays, with comments preserved. |
| `yaml`, `yml` | Indented mappings and sequences with comments preserved. |
| `xml` | Indented elements. Mixed text, CDATA, and `xml:space="preserve"` stay intact. |
| `json` | Indented objects and arrays with original key order, duplicate keys, escapes, and number spelling. |
| `jsonl`, `ndjson` | Each line formatted independently. Malformed records stay visible. |

CSV and TSV tables start with wrapping off each time you enter pretty mode.
Use Left and Right to pan by field or press `S` to wrap long rows. Press
`P` to return to the original text with its previous wrapping setting.

CSV and TSV tables show likely headers in bold cyan and booleans in blue.
A first row of nonempty text labels is treated as a header when more
rows follow. Numeric columns align to the right, including decimals,
negative values, and scientific notation. Empty cells do not affect
alignment. Mixed columns and zero-padded IDs stay left-aligned.

When the header scrolls out of view, a copy stays at the top of each
pane above a thin gray line. The pinned labels move with the
table as you pan left or right. Neither the copy nor the separator is
selectable. Press `g` to return to the original header and select its text.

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
The status bar shows the byte range of the blocks on screen and the
total input size. Automatic pane widths use a local sample.
A selection clears when one of its endpoints leaves the cache.

For a single long line of raw JSON, press `S` to turn off wrapping.
Each row shows the start of a block. Press `G` then `$` to see the final
bytes, or `0` to return to the left edge.

Large JSON documents starting with `{` or `[` are formatted as you browse.
Flowless assumes the document is well formed, so malformed input can show
incorrect indentation. Very long lines can break across blocks. JSON Lines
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

Open a file with `flowless src/main.rs` or `flowless Cargo.toml` to see
syntax colors. Flowless checks the file name and extension, then tries
the first line if the name is unfamiliar. It uses your terminal’s palette.

Pipes keep their original colors by default. Use `--detect-syntax` to
look for first-line clues such as a shebang, `fn main(`, or a JSON
object with a quoted key. For short snippets or pretty-printed JSON
that starts with just `{`, choose the language yourself.

```bash
cat script | flowless --detect-syntax
git show HEAD:src/main.rs | flowless -l rust
flowless --language json response.txt
flowless --list-languages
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

Flowless detects `diff --git` headers automatically. It preserves existing
ANSI colors in other input unless you explicitly replace or remove them.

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

## Development

Run `make check` for a quick build check, `make format` to format the code,
and `make lint` and `make test` for the standard checks. Use `make test-diff`
to run just the patch tests.

On macOS and Linux, `make test` includes interactive tests in isolated
pseudo-terminals. Run just those tests with `make test-terminal`. They
need access to a controlling terminal (`/dev/tty`) for piped input.

### Coverage

Run `make coverage` to see line coverage by file and open
[`target/coverage/index.html`](target/coverage/index.html) to inspect
individual lines. The report excludes test code and benchmarks.

Use Python 3.9 or newer and LLVM tools matching your Rust compiler.
With rustup, run `rustup component add llvm-tools-preview`. For other
Rust installations, put `llvm-cov` and `llvm-profdata` on PATH or set
`LLVM_COV` and `LLVM_PROFDATA` to the executable paths.

### Benchmarks

Run `make bench` to time colored log updates in batches of 100 lines.
It measures decoding and document updates, excluding layout and terminal
drawing.

On macOS and Linux, run `make bench-display` to measure first-screen
latency, row scrolling, paging, resizing, live pipe updates, and backward
paging through unwrapped JSON. The report
shows the median, 95th percentile, and slowest sample in milliseconds.
Timings end when the pseudo-terminal receives the frame. They exclude
painting by your terminal emulator.

The benchmark opens a generated Rust patch in a 240 × 60 terminal and
resizes it to 180 terminal columns and back. To compare with an installed version,
run both commands on the same machine under similar load.

```sh
FLOWLESS_BENCH_BIN="$HOME/bin/flowless" make bench-display
make bench-display
```

Run `make bench-table` to measure the first page of a 50-column CSV
and TSV and the cost of widening a column with 500 rows in memory.
It also measures backward paging from the end of a wide CSV with
pretty-printing off and long lines clipped. The report shows median and
95th percentile times across 21 samples.
