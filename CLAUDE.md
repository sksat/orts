# CLAUDE.md

## Project Overview

orts is a numerical computation and optimization platform for spacecraft simulation — orbital and attitude dynamics.

- Design doc (why): [DESIGN.md](DESIGN.md)
- Architecture map (what): [ARCHITECTURE.md](ARCHITECTURE.md)
- crate / package inventory and roles: see the Project Structure tables in [README.md](README.md)
- Release process: see [RELEASING.md](RELEASING.md)

## Workflow

1. Before starting implementation, get a smart-friend review of the plan
2. For architecture-level changes, update DESIGN.md first, then implement; keep ARCHITECTURE.md (en/ja) in sync when the structure changes
3. Before committing, run `cargo fmt` / `cargo clippy --workspace -- -D warnings` / the relevant tests / `pnpm lint`
4. Changes touching logic, APIs, or design get an external review via the code-review-gpt skill before commit (typo fixes and mechanical replacements may skip it); after addressing findings, re-review until it passes
5. After pushing, checking the CI result is part of the task

## Design & Code Conventions

- Keep responsibilities strictly separated across crates and modules — that separation is what enables parallel development and independent testing
- Name things after what they actually are (e.g. whether a value is ground truth or noisy, whether an implicit default exists — make it readable from the name)
- Define magic numbers as constants, or comment their rationale
- Leave a TODO comment when deferring work
- When adding a new library, look up the latest stable version first; don't pin an old version

## Testing

- TDD-first: verify behavior with unit tests before integrating. When you find a bug, write a reproducing test first, then fix it (regression prevention)
- For numerical-dynamics changes, validate against reference implementations such as Orekit (fixture generators live in tools/)
- For behavior-preserving refactors, pin the existing behavior with characterization tests, including boundary inputs; for floating-point code, also non-finite inputs (`NaN`, `±∞`)
- When changing parts that are hard to mock (WebSocket communication, data flow, UI integration), also run the Playwright E2E tests (use the Playwright CLI, not MCP tools)
- Make every test state what it verifies; don't write tautological tests
- Before attributing a failure to a "pre-existing issue" or "flakiness", show evidence such as a reproduction
- To delete tests or test modules, first enumerate the targets, reasons, and coverage status for user review

## Build & Environment Footguns

- `plugin-sdk/examples/` is a standalone workspace (`cargo component build`, target `wasm32-wasip1`); `cargo test --workspace` does not cover it
- Some crates have no_std / wasm checks in CI (per-feature clippy in the lint job for no_std; wasm32 via the wasm-pack jobs such as viewer-build). `.github/workflows/ci.yml` is the source of truth — when changing such a crate, run the same checks locally
- `cargo test -p orts-cli` regenerates the TypeScript bindings in `viewer/src/protocol/generated/` (`TS_RS_EXPORT_DIR` in `.cargo/config.toml`), and CI enforces a clean diff — after changing protocol types, regenerate and commit
- `.cargo/config.toml` configures the mold + clang linker; a non-empty global `RUSTFLAGS` silently disables it
- Python helper scripts (under examples/ and tools/) are managed with uv

## Agent Working Rules

- For heavy commands (e.g. `cargo test --workspace`), save the full log to a file outside the worktree and extract what you need from it; don't truncate with `| tail` from the start
- Don't Read large binary artifacts (gifs, images, etc.) yourself — leave judging them to human eyes. Don't commit newly generated large binaries without user approval

## Documentation

- Verify technical claims (CHANGELOG, docs, etc.) against the implementation and tests before writing them down
- In Japanese documents, don't transliterate English technical terms into katakana (crate, not クレート)
- Use a negation ("not A, but B") only where it records a rejected alternative or an actual failure mode; decorative contrasts read as filler
