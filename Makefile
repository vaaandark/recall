.PHONY: test lint fmt build-cli install-cli build-desktop check-all

fmt:
	cargo fmt --all -- --check

lint:
	cargo clippy --workspace --all-targets -- -D warnings

test:
	cargo test --workspace

build-cli:
	cargo build --release -p recall-cli

install-cli: build-cli
	mkdir -p $(HOME)/.local/bin
	cp target/release/recall $(HOME)/.local/bin/recall
	@echo "Installed recall to $(HOME)/.local/bin/recall"

build-desktop:
	cd apps/desktop && npm install && npm run build && cd src-tauri && cargo check

check-all: fmt lint test build-desktop
