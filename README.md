# Flowless

Flowless is a pager for wide terminals. It works a lot like `less`, but content flows across multiple panes, allowing you to take advantage of extra terminal space and see more of a file or stream at once. It also has a few other niceties, such as:

* Syntax highlighting (works even in Git diff/log patches!)
* Pretty-printing (JSON, JSONL, XML, etc.)
* CSV/TSV formatting

It's fast too! Paging through a 1GB file and a 1KB file won't feel much different, because Flowless reads at an offset and backtracks only as far as it needs to do syntax highlighting or pretty-printing.

![Six JSON Lines records flowing down three panes, two records per pane](docs/readings.png)

## Install

### Homebrew

```sh
brew install davesque/tap/flowless
```

### From source

```sh
git clone https://github.com/davesque/flowless.git
cd flowless
cargo install --locked --path .
```

## Quick start

```sh
seq 1 1000 | flowless -n 3
git log -p -10 | flowless
flowless -p data.csv
flowless --list-languages | flowless -f tsv
flowless -F server.log
```

Omit `-n` to let Flowless choose the pane count. While reading, use
`:panes 2` to switch to two panes or `:panes auto` to switch back.

## Features

- Syntax highlighting for over 200 languages and file formats
- Git diffs with syntax highlighting and word-level changes
- Pretty-printing for JSON, JSON Lines, CSV, TSV, TOML, YAML, and XML
- Pinned CSV and TSV headers, with original delimiters preserved on copy
- Forward and backward regex search
- Mouse selection and clipboard support
- On-demand loading of large files
- Follow mode for live logs

## Key bindings

| Keys | Action |
| --- | --- |
| `j` / `k` | Forward / back one row |
| `h` / `l` | Back / forward one pane |
| `f` / `b` | Forward / back one screen |
| `g` / `G` | Start / end of file |
| `[` / `]` | Previous / next file in a Git diff |
| `/` and `?` | Search forward / backward |
| `P` | Toggle pretty-printing |
| `S` | Toggle line wrapping |
| ← / → | Pan when wrapping is off |
| `:h` | Show help |
| `q` | Quit |

## Documentation

- [User guide](docs/guide.md)
- [Development guide](docs/development.md)
- [Roadmap](docs/roadmap.md)

## License

[MIT](LICENSE) © 2026 David Sanders.
