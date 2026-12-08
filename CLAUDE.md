# CLAUDE.md

orts is a numerical computation and optimization platform for spacecraft simulation — orbital and attitude dynamics.

- Design doc (why): [DESIGN.md](DESIGN.md)
- Architecture map (what): [ARCHITECTURE.md](ARCHITECTURE.md)
- crate / package inventory and roles: see the Project Structure tables in [README.md](README.md)
- Release process: see [RELEASING.md](RELEASING.md)

## Principles

- **A result is only as good as its reference.** orts exists to produce dynamics people can trust. Validate numerical changes against an independent reference — Orekit fixtures (generators live in tools/), ERFA, or an analytical oracle. A test that only re-runs the implementation proves nothing.
- **Make the wrong thing unwritable.** Frames, time scales and units live in types. Conflicting or ambiguous input is rejected, not resolved by a silent default: a fallback makes what the user asked for and what was computed disagree without anyone noticing.
- **Make each decision once, and let everything else consume it.** When two places derive the same decision from raw input (which models a run installs, whether an attitude is usable, which frame a run uses), they eventually disagree and neither can be trusted. Environment models are registered only in `orts::setup` for this reason. Review findings that keep coming back in the same shape usually mean a decision has no single owner — fix the design, not the instance.
- **Fix the cause, not the symptom.** Prefer the root-cause fix over containing it; when both are viable, lay out both.
- **Dependencies point one way.** Foundation → environment → simulation → application, with responsibilities strictly separated across crates and modules, so each part can be developed and tested on its own.
- **Same input, same output.** Runs are reproducible: sensor noise is keyed by seed and time, WASM guests run on the deterministic Pulley interpreter.
- **Record the why.** DESIGN.md holds intent, constraints and rejected alternatives. Architecture-level changes update DESIGN.md first, then the code; keep ARCHITECTURE.md (en/ja) in sync when the structure changes.
- **Name things after what they actually are** (e.g. whether a value is ground truth or noisy, whether an implicit default exists — make it readable from the name).

## Workflow

- Before starting implementation, get a smart-friend review of the plan
- Before committing, run `cargo fmt` / `cargo clippy --workspace -- -D warnings` / the relevant tests / `pnpm lint`
- Changes touching logic, APIs, or design get an external review via the code-review-gpt skill before commit (typo fixes and mechanical replacements may skip it); after addressing findings, re-review until it passes
- When adding a new library, look up the latest stable version first; don't pin an old version

## Testing

- TDD-first: verify behavior with unit tests before integrating
- For behavior-preserving refactors, pin the existing behavior with characterization tests, including boundary inputs; for floating-point code, also non-finite inputs (`NaN`, `±∞`)
- When changing parts that are hard to mock (WebSocket communication, data flow, UI integration), also run the Playwright E2E tests (use the Playwright CLI, not MCP tools)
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
