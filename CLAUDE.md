# CLAUDE.md

orts is a numerical computation and optimization platform for spacecraft simulation — orbital and attitude dynamics.

- Design doc (why): [DESIGN.md](DESIGN.md)
- Architecture map (what): [ARCHITECTURE.md](ARCHITECTURE.md)
- crate / package inventory and roles: see the Project Structure tables in [README.md](README.md)
- Release process: see [RELEASING.md](RELEASING.md)

## Principles

- **Test first, and trust numerical results only against an independent reference.** Verify behavior with unit tests before integrating (TDD-first). Validate numerical and dynamics changes against an external oracle (Orekit fixtures in tools/, ERFA, or an analytical solution); a test that only re-runs the implementation proves nothing.
- **Make the wrong thing unwritable.** Encode frames, time scales and units in types, name values for what they actually are (ground truth or noisy, defaulted or explicit), and reject ambiguous input instead of filling in a silent default.
- **Derive each decision once, then pass it down.** A decision such as which force models a run installs, whether an attitude is usable, or which frame applies is resolved in one place from raw input and consumed everywhere else as a value. Re-deriving it in several places lets them drift apart.
- **Keep dependencies one-way.** Dependencies flow foundation → environment → simulation → application, and each crate and module owns a single responsibility so it can be developed and tested in isolation.

## Project Rules

- For architecture changes, update DESIGN.md first, then implement; keep ARCHITECTURE.md (en/ja) in sync when the structure changes
- Get a smart-friend review of the plan before implementing. Changes touching logic, APIs, or design get a code-review-gpt review before commit (typo fixes and mechanical replacements may skip it); re-review after fixes until it passes
- When changing parts that are hard to mock (WebSocket communication, data flow, UI integration), also run the Playwright E2E tests (use the Playwright CLI, not MCP tools)
- Verify technical claims (CHANGELOG, docs, etc.) against the implementation and tests before writing them down
- In Japanese documents, don't transliterate English technical terms into katakana (crate, not クレート), and use a negation ("not A, but B") only where it records a rejected alternative or an actual failure mode

## Build & Environment Footguns

- `cargo test -p orts-cli` regenerates the TypeScript bindings in `viewer/src/protocol/generated/` (`TS_RS_EXPORT_DIR` in `.cargo/config.toml`), and CI enforces a clean diff — after changing protocol types, regenerate and commit
- `plugin-sdk/examples/` is a standalone workspace (`cargo component build`, target `wasm32-wasip1`); `cargo test --workspace` does not cover it
- Some crates have no_std / wasm checks in CI (per-feature clippy in the lint job for no_std; wasm32 via the wasm-pack jobs such as viewer-build). `.github/workflows/ci.yml` is the source of truth — when changing such a crate, run the same checks locally
- `.cargo/config.toml` configures the mold + clang linker; a non-empty global `RUSTFLAGS` silently disables it
- Python helper scripts (under examples/ and tools/) are managed with uv
