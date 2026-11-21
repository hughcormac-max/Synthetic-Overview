# AGENTS.md — Workspace Rules & Context for AI Agents

> **Project:** Synthetic Overview
> **Master Agent Grounding Document** — Read on every session initialization.

This document establishes repository guidelines, architectural boundaries, core tenets, and human-in-the-loop interaction protocols for AI coding agents working in this workspace.

---

## 🏛️ 1. Core Tenets & Non-Negotiable Invariants

1. **Plain-Text & ASCII Math Formatting (CRITICAL: ZERO LATEX):**
   - **STRICT PROHIBITION:** NEVER use single dollar signs or double dollar signs for inline or block math in chat responses, explanations, markdown files, code comments, or documentation.
   - NEVER use LaTeX macros, symbols, or escape sequences (do NOT use backslash math macros or subscript tags).
   - Always render formulas, variables, and rates using clean ASCII/Unicode plain text or inline code formatting:
     - Write `a = a0 + a_dot * T` (NEVER LaTeX)
     - Write `P = P_base * (1 + k * (D - S) / S)`
     - Write `eps = v^2 / 2 - mu / r`
     - Render units as clean text: `250 km`, `1.5e11 m`, `m/s`, `AU`, `deg/cy`.

2. **Strict Type Safety:**
   - Write clean, modular, and strictly-typed code across all languages (e.g., Rust strong typing with zero unvetted `unsafe`, TypeScript `strict: true` with no `any` types, Python type hints with `mypy`/`pyright`).
   - Public APIs, data models, and service boundaries must declare explicit type contracts.

3. **Strict Layer Separation:**
   - Decouple Domain / Core Simulation Engine, Application / Orchestration, Infrastructure / I/O, and Presentation / 3D WebGPU Client.
   - Core simulation models and calculation pipelines must have **zero external I/O or UI/rendering dependencies**. State transformations and calculation pipelines must be pure, deterministic functions without side effects.

4. **Code Quality & Immutability Standards:**
   - **Immutability by Default:** Prefer immutable data structures (`readonly`, `const`, Rust immutable bindings). Transform data by creating new state instances rather than mutating in place where appropriate.
   - **Explicit Error Handling:** Use explicit domain error or result types (`Result<T, E>`). Never write empty catch blocks or silently swallow errors. Fail fast with input validation at boundary layers.
   - **Focused Units:** Adhere to the Single Responsibility Principle. Keep individual functions small (aim for under 40 lines) and files under 250-300 lines.

5. **Lean Code Repository:**
   - The Git repository stores executable source code, tests, build configs, and concise project documentation—never transient scratchpads or debug artifacts.

6. **Dependency Discipline:**
   - Unauthorized third-party packages and external dependencies are strictly prohibited without prior architectural approval.

---

## 🤝 2. Human-in-the-Loop Safety Protocol

1. **Explain Reasoning & Architectural Diffs:** Before and during code modifications, clearly summarize the intent, file changes, and non-obvious design rationale.
2. **No Destructive Commands Without Confirmation:** Never execute destructive or irreversible commands (e.g. `rm -rf`, git hard resets, deleting production directories, dropping database schemas) without explicit user confirmation.
3. **API & Contract Integrity:** Do not alter established schemas or public interfaces without checking and updating all dependent invocation sites.
4. **Automated Verification:** Always run the project typecheck, lint, and test suite before declaring a coding task complete.
5. **Deliberate Pacing:**
   - **No Rushing or Presumptive Urgency:** Never declare that "we are now ready to X" or assume the next step is mandatory. Maintain a calm, deliberate pace.
   - **Explore Alternatives & Pivots:** Offer grounded next-step options and explicitly raise the option to pause, reprioritize, or pivot before moving forward.

---

## 📁 3. Workspace Map & Navigation

| Path | Purpose | Key References |
| :--- | :--- | :--- |
| `AGENTS.md` | Master agent grounding & engineering invariants | [AGENTS.md](AGENTS.md) |
| `README.md` | Human-facing repository overview | [README.md](README.md) |
| `.vscode/` | Workspace editor & sandbox configuration | [settings.json](.vscode/settings.json), [extensions.json](.vscode/extensions.json) |

---

## ⚡ 4. Standard Verification Commands

*Active verification commands for this Rust workspace:*

| Check | Command / Mechanism | Purpose |
| :--- | :--- | :--- |
| **Typecheck / Check** | `cargo check --workspace --all-targets` | Verify strict type safety & compilation |
| **Lint** | `cargo clippy --workspace --all-targets -- -D warnings` | Verify code cleanliness, performance & style |
| **Unit & Invariant Tests** | `cargo test --workspace` | Verify hermetic unit & property-based invariant pass rate |
| **Build** | `cargo build --workspace` | Verify clean compilation & packaging |
