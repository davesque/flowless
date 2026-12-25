# Flowless

Flowless is a terminal pager for wide screens. It works much like `less`,
except text flows down one pane and into the next, like newspaper columns.

![Six JSON Lines records flowing down three panes, two records per pane](docs/readings.png)

## Install

### Homebrew (coming in 1.0)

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
