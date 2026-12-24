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

Choose the column count with `-n` or `--columns`. The default is two.
Long lines wrap to the column width. The status bar counts displayed rows,
including wrapped continuations.

| Keys | Movement |
| --- | --- |
| `j`, `e`, Down, Enter | Forward one row |
| `k`, `y`, Up | Back one row |
| `l`, Right / `h`, Left | Forward / back one column |
| `d` / `u` | Forward / back half a screen |
| `f`, Space, Page Down / `b`, Page Up | Forward / back a full screen |
| `g`, Home / `G`, End | Start / end |
| `q`, Esc, Ctrl+C | Quit |

## Git patches

Flowless detects `diff --git` headers. With Delta installed, added and
removed lines keep their signs and have distinct backgrounds. Code inside
the patch gets language-specific colors. Use `--diff` to request Delta
explicitly or `--plain` to skip it. Existing ANSI colors are supported.

Flowless waits for the whole input before opening. Use finite commands
such as `git log -p -20`. Redirecting output to a file or pipe passes
through the original bytes.

## Development

Run `make check` for a quick build check, `make format` to format the code,
and `make lint` and `make test` for the standard checks. Run `make test-diff`
with Delta installed to check highlighting.
