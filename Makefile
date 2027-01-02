RUSTFMT_FLAGS := --config imports_layout=Vertical

.PHONY: check
check:
	cargo check --workspace --all-targets --locked

.PHONY: format
format:
	cargo fmt --all -- $(RUSTFMT_FLAGS)

.PHONY: lint
lint:
	cargo fmt --all --check -- $(RUSTFMT_FLAGS)
	cargo clippy --workspace --all-targets --locked -- -D warnings

.PHONY: test
test:
	cargo test --workspace --locked

.PHONY: build
build:
	cargo build --workspace --locked

.PHONY: release
release:
	cargo build --workspace --release --locked

.PHONY: install
install:
	cargo install --path . --locked

.PHONY: run
run:
	cargo run --locked

.PHONY: demo
demo:
	seq 1 1000 | cargo run --quiet --locked -- -n 3

.PHONY: test-diff
test-diff:
	cargo test --locked patch

.PHONY: compare-scratch
compare-scratch:
	cargo test --locked --bin flowless compare_scratch -- --ignored --nocapture

.PHONY: bench
bench:
	cargo test --locked --release --bin flowless benchmark_stream -- --ignored --nocapture

.PHONY: test-terminal
test-terminal:
	cargo test --locked --test terminal

.PHONY: coverage
coverage:
	python3 scripts/coverage.py

.PHONY: bench-display
bench-display:
	cargo test --locked --release --test display -- --ignored --nocapture --test-threads=1

.PHONY: bench-table
bench-table:
	cargo test --locked --release --bin flowless benchmark_table -- --ignored --nocapture
