# Flowless architecture review

## Where changes belong

- [CLI options](../src/cli.rs) resolve command-line flags. [Redirected output](../src/redirect.rs) handles files and pipes when stdout goes to another program. [Events](../src/events.rs) coordinates the terminal reader with incoming data.
- [Input](../src/input.rs) keeps small documents in memory, switches large files to seekable reads, and spools large streams. The [page cache](../src/document/cache.rs) tracks byte offsets and parser checkpoints. It can read in either direction without an absolute line number.
- [Storage](../src/document/storage.rs) supplies an input length and exact byte ranges. Tests substitute a [virtual 1 GiB JSON document](../src/document/tests.rs) for a file. It generates the requested parts of numbered segments, including reads that start inside a UTF-8 character or span multiple segments.
- [Long lines](../src/document/long.rs) retain a range and a movable slice of text. A raw line ends at a source line break. Pretty-printing supplies logical line breaks of its own. [Layout](../src/pager/layout.rs) turns each logical line into one clipped row or several wrapped rows. Storage boundaries do not define rows.
- [Format settings](../src/pretty/formats.rs) choose whole-document formatting for TOML, YAML, and XML, fragments for JSON, records for JSONL, and table layout for CSV and TSV. A whole document beyond the formatting limit stays readable as plain input.
- [Tables](../src/pretty/table.rs) share column inference and cell layout between interactive and redirected output. Interactive rows keep the original record, decoded fields, and field positions. Retaining those fields costs memory per cached row and avoids reparsing when a column widens.
- [Logical lines](../src/document.rs) carry their own source maps. A mapped selection can recover quotes, delimiters, and line endings. A plain line uses its displayed glyphs. Both kinds can coexist when a page contains malformed data.
- [Window](../src/pager/window.rs) connects page loading to the pager. It converts viewport margins to logical line counts for eviction. It also coordinates reflow and selection relocation after table layout changes. Selections can include a pinned header once at the start. Separators are excluded.

Window still knows about both the viewport and table layout. If another format needs to realign cached lines, use that second case to decide which operations belong in a shared interface.

## Verification

Compared with `c8ed6d5`, Rust source and tests grew from 7,555 to 8,190 physical lines. Counting standalone test files and trailing test modules separately gives approximately 3,986 to 4,337 source lines and 3,569 to 3,853 test lines. The application entry point shrank from 380 to 111 source lines. Cargo.toml and Cargo.lock are unchanged, with 17 direct runtime dependencies and four development dependencies on macOS.

The review run passed 132 tests. `make coverage` measured 2,722 of 2,732 executable lines (99.6%). The three ignored benchmarks ran separately. Tests cover source fidelity during width changes, mixed formatted and raw pages with explicit syntax highlighting, cache eviction margins, output strategy selection, and event dispatch.

## Release measurements

These are local observations. Timing varies with the machine and workload. `make bench-table` measures 21 runs per format with 500 rows and 50 columns. The last row widens a column and changes its inferred type. The baseline is the same benchmark at `1999723`.

| Operation | Baseline median | Final median | Final p95 |
| --- | ---: | ---: | ---: |
| CSV first page | 0.54 ms | 0.29 ms | 0.48 ms |
| CSV width change | 5.72 ms | 2.37 ms | 3.40 ms |
| TSV first page | 0.53 ms | 0.27 ms | 0.28 ms |
| TSV width change | 5.63 ms | 2.16 ms | 2.26 ms |

`make bench-display` measured a Rust patch in a 240 × 60 terminal. The comparison used the previously installed executable via `FLOWLESS_BENCH_BIN`.

| Operation | Installed median | Final median |
| --- | ---: | ---: |
| First frame | 20.96 ms | 20.99 ms |
| Scroll one row | 0.41 ms | 0.42 ms |
| Page forward | 4.20 ms | 4.20 ms |
| Resize | 1.62 ms | 1.61 ms |
| Pipe write to frame | 0.10 ms | 0.10 ms |

The new build had a 208 ms maximum startup time in one run. After copying both executables to the same temporary directory, the first benchmark runs peaked at 191 ms for the old build and 106 ms for the new one. Repeat runs peaked near 22 ms for both. The cause remains unconfirmed.

`make bench` processed 5,000, 10,000, and 20,000 stream lines in 0.96, 1.67, and 3.29 ms. Peak memory usage was not measured.
