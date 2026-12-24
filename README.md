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
wrap to the column width. The status bar counts displayed rows, including
wrapped continuations.

| Keys | Movement |
| --- | --- |
| `j`, Down, Enter | Forward one row |
| `k`, Up | Back one row |
| `e` / `y` | Forward / back five rows |
| `h` / `l` | Back / forward one column |
| Left / Right | Pan all columns left / right by half a column width |
| `S` | Toggle line wrapping and reset horizontal position |
| `?` | Show or close help. Use `j` and `k` to scroll help |
| `d` / `u` | Forward / back half a screen |
| `f`, Space, Page Down / `b`, Page Up | Forward / back a full screen |
| `g`, Home / `G`, End | Start / end |
| `F` | Jump to the end and follow new lines, or stop following |
| Ctrl+C, Ctrl+X, Esc | Stop following and stay in the pager |
| `q` | Quit (Esc and Ctrl+C also quit during normal reading) |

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

## Colors and Git patches

Flowless detects `diff --git` headers. With Delta installed, added and
removed lines keep their signs and have distinct backgrounds. Code inside
the patch gets language-specific colors. Other text keeps its ANSI colors.

- `git diff --color=always | flowless -R` keeps Git’s colors and skips Delta.
  You can also use `--preserve-color`.
- `flowless --diff changes.patch` replaces existing colors with Delta
  highlighting, even without a Git header.
- `flowless --no-color` removes input colors and shows a monochrome pager.

Redirecting output to a file or pipe preserves the original bytes unless
you use `--no-color`, which strips ANSI escapes.

## Development

Run `make check` for a quick build check, `make format` to format the code,
and `make lint` and `make test` for the standard checks. Run `make test-diff`
with Delta installed to check highlighting.

Run `make bench` to time colored log updates in batches of 100 lines.
It measures decoding and document updates, excluding layout and terminal
drawing.
