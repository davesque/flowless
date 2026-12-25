# Developing Flowless

Use stable Rust with Cargo, rustfmt, Clippy, and Make. From the repository
root, run `make demo` to open 1,000 numbered lines in three panes.
Press `q` to quit. Run `make build` for a debug build or
`cargo build --release --locked` for an optimized binary.

See the [architecture review](architecture.md) for the layout of the code
and the [roadmap](roadmap.md) for planned work.

## Checks

Run `make check` for a quick build check, `make format` to format the code,
and `make lint` and `make test` for the standard checks. Use `make test-diff`
to run just the patch tests.

On macOS and Linux, `make test` includes interactive tests in isolated
pseudo-terminals. Run just those tests with `make test-terminal`. They
need access to a controlling terminal (`/dev/tty`) for piped input.

The large JSON tests generate byte ranges on demand. They require no
fixture file. If you have the original demo at `scratch/pathological.json`,
run `make compare-scratch` to check every byte against the generated data.

### Coverage

Run `make coverage` to see line coverage by file and open
`target/coverage/index.html` to inspect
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
latency, row scrolling, paging, resizing, live pipe updates, backward
paging through wrapped JSON, and panning to either end of a single line.
The report shows the median, 95th percentile, and slowest sample in milliseconds.
Timings end when the pseudo-terminal receives the frame. They exclude
painting by your terminal emulator.

The benchmark opens a generated Rust patch in a 240 × 60 terminal and
resizes it to 180 terminal columns and back. To compare with an installed version,
run both commands on the same machine under similar load.

```sh
FLOWLESS_BENCH_BIN="$(command -v flowless)" make bench-display
make bench-display
```

Run `make bench-table` to measure the first page of a 50-column CSV
and TSV and the cost of widening a column with 500 rows in memory.
It also measures backward paging from the end of a wide CSV with
pretty-printing off and long lines clipped. The report shows median and
95th percentile times across 21 samples.
