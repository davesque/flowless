# Flowless

Flowless is a terminal pager for wide screens. Read down the left pane,
then continue at the top of the next. Press `j` to move the whole view
forward one row, or `l` to bring the next pane over to the left.

![Flowless showing JSON Lines in three panes. Records 101 and 102 are on the left, 103 and 104 in the middle, and 105 and 106 on the right.](docs/readings.png)

## Install

### Homebrew

```sh
brew install davesque/tap/flowless
```

### From source

Build and install Flowless with stable Rust and Cargo.

```sh
git clone https://github.com/davesque/flowless.git
cd flowless
cargo install --locked --path .
```

## Quick start

Try a numbered sequence to see how the panes fit together.

```sh
seq 1 1000 | flowless -n 3
```

Press `j` and `k` to scroll, `:h` followed by Enter for help, and `q` to quit.
Omit `-n` to let Flowless choose the pane count. Change it while reading
with `:panes 2` or `:panes auto`.

```sh
git log -p -10 | flowless
flowless -p data.csv
flowless --list-languages | flowless -f tsv
flowless -F server.log
```

## What you can do

- **Review Git patches.** See syntax highlighting inside added and removed
  lines, with changed words highlighted in place. No external diff tool is needed.
- **Browse structured data.** Press `P` to switch between raw and formatted
  JSON, JSON Lines, CSV, TSV, TOML, YAML, or XML.
- **Read wide tables.** Pan by field with ← and →. Press `H` to toggle
  header detection. Select text and press `c` to copy the original CSV or TSV.
- **Search and follow logs.** Use `/` or `?` for regex search and `n` or `N`
  to repeat or reverse it. Press `F` to follow new lines and Esc to stop following.
- **Jump through large files.** Press `G` to go to the end or `g` to return
  to the start. Flowless loads large files in sections as you read.

## Key bindings

| Keys | Action |
| --- | --- |
| `j` / `k` | Move forward / back one display row |
| `h` / `l` | Move back / forward one pane |
| `f` / `b` | Move forward / back one screen |
| `S` | Toggle line wrapping |
| ← / → | Pan left / right when wrapping is off |
| `:h` | Show all bindings |
| `q` | Quit |

See the [user guide](docs/guide.md) for all bindings, search options,
mouse selection, and [large-file behavior](docs/guide.md#browse-large-files).
Run `flowless --help` for command-line options.

## Development

See the [development guide](docs/development.md) for build, test, and
benchmark instructions, or explore the [roadmap](docs/roadmap.md).

## License

[MIT](LICENSE) © 2026 David Sanders.
