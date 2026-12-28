# Contributing to Recall

Thank you for helping improve Recall!

## Repository Rules

1. **English-only source and documentation**: All code, comments, tests, UI strings, and documentation must be written in English (enforced by CI).
2. **Zero real session data**: Never commit real session IDs, personal usernames, API keys, or private repository paths in tests or examples.
3. **Read-only host access**: Providers must never write to or lock host IDE/CLI storage files.
4. **Zero local ML weights**: Keep Recall lightweight; do not introduce local LLM or embedding model weight downloads.

## Development Workflow

```bash
# Run formatting, strict clippy, all Rust unit/integration tests, and desktop checks
make check-all

# Or run individually:
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd apps/desktop && npm ci && npm run build
cd apps/desktop/src-tauri && cargo clippy --all-targets -- -D warnings && cargo check
```

## Adding a New IDE / CLI Provider

- For quick experimentation or niche tools, start with an **external JSON-RPC plugin** following [docs/PROVIDER_PROTOCOL.md](docs/PROVIDER_PROTOCOL.md).
- For widely used coding agents, add a built-in provider in `crates/recall-providers/src/`, register it in `ProviderRegistry::load`, and add an isolated fixture-based test in `crates/recall-providers/tests/parsers_and_external.rs`.

## Pull Request Checklist

- [ ] `make check-all` passes locally with zero warnings
- [ ] Unit or integration tests cover new behavior or parser formats
- [ ] Documentation updated (`README.md` / `docs/`) if CLI flags, config keys, or protocols changed
- [ ] No real user data or non-English strings introduced
