# Flowless

Read one file or command across several terminal columns. Text flows down
the left column and continues at the top of the next. Press `j` once and
every column advances by one row.

## Try it

Use stable Rust, Cargo, and Make. On macOS, install Git patch highlighting
with `brew install git-delta`.

```bash
make demo
```

The demo shows 1,000 numbered lines in three columns. Press `q` to quit.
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

Flowless picks the column count automatically. It measures nonempty lines
and targets the width that fits 90% of them, within a range of 60 to 100
terminal cells. It accounts for dividers, avoids empty columns on short
inputs, and adjusts when you resize the terminal.

Use `-n 3` or `--columns 3` to request three columns instead. Long lines
wrap to the column width. For small inputs the status bar counts display rows,
including wrapped continuations.

| Keys | Movement |
| --- | --- |
| `j`, Down, Enter | Forward one row |
| `k`, Up | Back one row |
| `e` / `y` | Forward / back five rows |
| `J` / `K` | Forward / back one row, even past the file edges |
| `E` / `Y` | Forward / back five rows, even past the file edges |
| `h` / `l` | Back / forward one column |
| Left / Right | Pan all columns left / right by half a column width |
| `S` | Toggle line wrapping and reset horizontal position |
| `?` | Show or close help. Use `j` and `k` to scroll help |
| `d` / `u` | Forward / back half a screen |
| `f`, Space, Page Down / `b`, Page Up | Forward / back a full screen |
| `g`, Home / `G`, End | Start / end |
| `P` | Toggle JSON or JSON Lines pretty-printing |
| `F` | Jump to the end and follow new lines, or stop following |
| Ctrl+C, Ctrl+X, Esc | Stop following and stay in the pager |
| `q` | Quit (Esc and Ctrl+C also quit during normal reading) |

## Select and scroll with the mouse

Drag with the left mouse button to highlight code without changing your
clipboard. Partial lines highlight just the selected characters. Select a
whole line to extend the highlight to the edge of the column. Highlights
stay with the text as you scroll. Left-click to clear them.

Right-click the highlight and choose **Copy**, or press `c` directly.
Press Esc or click outside the menu to dismiss it. Only the text you drag
over gets copied, in column order. Copies keep tabs and original line breaks
and omit soft wraps, column dividers, colors, and `~` markers.

Flowless uses `pbcopy` on macOS, `clip.exe` on Windows, `wl-copy` on
Wayland, and `xclip` on X11. The status bar shows whether the copy succeeded.

Each wheel step scrolls one display row. You can scroll past either
end without enabling any options. Scrolling pauses follow mode.

## Position code near the start or end

Press `G` then `E` to leave five rows below the file, or `g` then `Y` to leave
five rows above it. Use `J` and `K` for single rows. These uppercase
keys work without any options.

To let ordinary scrolling cross the file edges too, enable either option
or combine them. Both are off by default.

```bash
flowless --scroll-past-start --scroll-past-end src/main.rs
```

With `--scroll-past-start`, press `g` then `b` to put the first row at the
bottom of the last column.
With `--scroll-past-end`, press `G` then `f` to put the last row at the top
of the first column. A `~` marks each row outside the file as you scroll
past either edge.

Use `j` and `k` to adjust the position one display row at a time. The
markers never count toward the row numbers. Press `g` or `G` to return
to the usual first or last screen.

## Follow a log

```bash
flowless -F server.log
tail -f server.log | flowless --follow
```

Press `F` while reading to follow the latest output. You can also start
with `+F`. The green FOLLOW indicator stays on as the last column fills.
Press Ctrl+C to pause, scroll back, then press `F` to catch up.

Flowless follows the open file, including when it shrinks. For logs
that rotate to a new file, use `tail -F server.log | flowless -F`.
Piped input continues to accumulate while you browse. All input stays
in memory until you quit.

## Long lines

Press Right to inspect a long line without wrapping. All columns share
the same horizontal position. Press `S` to return to wrapped text.
Start with wrapping off using `flowless -S` or `flowless --chop-long-lines`.

## Pretty-print JSON and JSON Lines

Use `-p` or `--pretty` for two-space indentation. Press `P` to switch
between formatted and original text. Key order, duplicate keys, string
escapes, and the spelling of numbers stay intact.

```bash
flowless -p response.json
flowless -p events.ndjson
printf '%s\n' '{"id":1}' '{"id":2}' | flowless --jsonl
```

For `.jsonl` and `.ndjson` files, `-p` formats each line independently.
Use `--jsonl` for the same behavior on a pipe or a file with another name.
Malformed records stay visible and formatting resumes on the next line.
For single JSON documents up to 256 KiB, incomplete or invalid input and
nesting beyond 128 levels stay in their original form.

## Browse large files

Open a large file directly for fast startup and seeking. Press `G` to jump
to the end, `g` to return to the start, or `F` to follow new records.

```bash
flowless application.log
flowless -p huge.json
flowless -F -p events.jsonl
```

Above 256 KiB, Flowless keeps a moving window of text around the screen.
The status bar shows the byte range of the block containing the top row
and the total input size. Automatic column widths use a local sample.
A selection clears when one of its endpoints leaves the cache.

Large JSON documents starting with `{` or `[` are formatted as you browse.
Flowless assumes the document is well formed, so malformed input can show
incorrect indentation. Very long lines can break across blocks. JSON Lines
records larger than 64 KiB may appear as unformatted fragments. Multiline
syntax colors can restart at block boundaries.

Large pipes use a temporary file for scrollback. Allow disk space for
the full stream. Closing Flowless releases the file. Git patches detected
in the first 8 KiB and inputs opened with `--diff` still use whole-input
buffering for Delta.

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

Flowless detects `diff --git` headers. With Delta installed, added and
removed lines keep their signs and have distinct backgrounds. Code inside
the patch gets language-specific colors. Flowless preserves existing ANSI
colors in other input unless you explicitly replace or remove them.

- `git diff --color=always | flowless -R` keeps Git’s colors and skips Delta.
  You can also use `--preserve-color`.
- `flowless --diff changes.patch` replaces existing colors with Delta
  highlighting, even without a Git header.
- `flowless --no-color` removes input colors and shows a monochrome pager.

Redirecting output to a file or pipe preserves the original bytes by
default. Use `--no-color` to strip ANSI escapes. Redirected JSON Lines
output is written one record at a time. For a single document, `--pretty`
checks the complete input before writing formatted JSON with a final
newline. Large single-document pipes can use temporary disk space.

## Development

Run `make check` for a quick build check, `make format` to format the code,
and `make lint` and `make test` for the standard checks. Run `make test-diff`
with Delta installed to check highlighting.

On macOS and Linux, `make test` includes interactive tests in isolated
pseudo-terminals. Run just those tests with `make test-terminal`. They
need access to a controlling terminal (`/dev/tty`) for piped input.

### Coverage

Run `make coverage` to see line coverage by file and open
[`target/coverage/index.html`](target/coverage/index.html) to inspect
individual lines. The report excludes test code and the benchmark.
It includes the optional Git patch tests when Delta is on your PATH.

Use Python 3.9 or newer and LLVM tools matching your Rust compiler.
With rustup, run `rustup component add llvm-tools-preview`. For other
Rust installations, put `llvm-cov` and `llvm-profdata` on PATH or set
`LLVM_COV` and `LLVM_PROFDATA` to the executable paths.

### Benchmark

Run `make bench` to time colored log updates in batches of 100 lines.
It measures decoding and document updates, excluding layout and terminal
drawing.
