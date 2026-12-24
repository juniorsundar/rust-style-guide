# Adoption and operations

Back to [README](../README.md) · [Agent contract](../agent-contract.md) · [Philosophy](philosophy.md) · [Deterministic guardrails](guardrails.md) · [Domain profiles](profiles.md)

`cargo-rsg` (invoked as `cargo rsg`) is the single Rust binary that installs, reconciles, verifies, and upgrades `rust-style-guide` across single-crate repositories and multi-crate workspaces. The Universal Core requires zero third-party `cargo-*` tools beyond the pinned `rust-toolchain.toml` components (`cargo`, `rustc`, `clippy`, `rustfmt`, `rustdoc`) and `cargo-rsg`.

## 1. Installing `cargo-rsg`

### Prebuilt static releases

Tagged releases on `juniorsundar/rust-style-guide` publish prebuilt archives and `SHA256SUMS.txt` for three targets.

- `x86_64-unknown-linux-musl`
- `aarch64-unknown-linux-musl`
- `aarch64-apple-darwin`

Download the archive matching your platform and target version `vX.Y.Z` from GitHub Releases, verify its checksum against `SHA256SUMS.txt`, and place `cargo-rsg` on your `PATH`.

### Source fallback

On other platforms or when building from source, install the tagged release directly with Cargo.

```bash
cargo install --git https://github.com/juniorsundar/rust-style-guide --tag v0.1.0 --locked cargo-rsg
```

## 2. Subcommands

### `cargo rsg init`

Onboard a fresh or existing repository (single-crate or workspace).

```bash
cargo rsg init [--profile <library|async>]... [--ratchet] [--with-deny]
```

- Writes pinned baseline metadata (`version = "X.Y.Z"`) into `Cargo.toml` and generates or reconciles managed config files.
- `--profile <p>` (repeatable) opts the crate into active Domain Profiles.
- `--ratchet` seeds an explicit, reason-bearing `exempt-crates` allowlist for existing workspace members (see [Legacy workspace ratcheting](#4-legacy-workspace-ratcheting)).
- `--with-deny` scaffolds a starter consumer-owned `deny.toml` once.
- Prints a short snippet to paste into `AGENTS.md` pointing to `cargo rsg contract`, `cargo rsg check --quick`, and `cargo rsg check`.

### `cargo rsg sync`

Idempotently upgrade and reconcile managed files after installing a new `cargo-rsg` release or editing `[package.metadata.rust-style-guide] profiles`.

```bash
cargo rsg sync [--dry-run] [--allow-dirty]
```

- Upgrades the pinned `version` in `Cargo.toml` to the installed `cargo-rsg` version.
- Reconciles `[workspace.lints]` / `[lints]`, `clippy.toml` (root and merged `async` crate-local), `rustfmt.toml`, `rust-toolchain.toml`, and crate-root `rsg:profile-begin`/`end` blocks.
- Deletes stale managed crate-local `clippy.toml` files and empty profile blocks when profiles are removed.
- Bumps any `juniorsundar/rust-style-guide/.github/workflows/check.yml@v...` reference under `.github/workflows/`.
- Refuses to modify managed files with uncommitted git changes unless `--allow-dirty` is passed. Use `--dry-run` to preview changes.

### `cargo rsg check`

Run the complete Universal Core and active Domain Profile gate fastest-first.

```bash
cargo rsg check [--quick] [--ci] [--fail-fast] [--format json] [--diff-base <ref>]
```

The command runs six stages in order.

1. Custom structural, AST, manifest, profile, version-pin, and config-drift checks
2. `cargo fmt --all --check`
3. `cargo clippy --workspace --all-targets -- -D warnings` (plus feature-matrix checks for `library` crates defining Cargo features)
4. `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items`
5. `cargo test --workspace` and `cargo test --doc`
6. Deterministic Production-vs.-Test suppression and `exempt-crates` audit summary

| Flag | Effect |
| --- | --- |
| `--quick` | Runs stages 1 to 3 only for fast inner-loop iteration and prints an explicit non-final banner. |
| `--ci` | Adds `--locked` and runs enabled optional ecosystem tools (`cargo-deny`, `cargo-semver-checks`, and optional advisory `cargo-machete`). |
| `--fail-fast` | Stops on the first failing stage instead of running all static stages (1 to 4) in one pass. |
| `--format json` | Emits machine-readable JSON output. |
| `--diff-base <ref>` | Adds an informational list of workspace crates touched relative to `<ref>`. |

### `cargo rsg contract`

Print the concise Philosophy and contract summary offline, filtered to the repository's active Domain Profiles, annotated with which workspace crates each profile governs, listing any `exempt-crates`, and stripped of relative Markdown links.

```bash
cargo rsg contract [-p <crate>] [--profile <p>] [--all]
```

- Defaults to the union of active profiles across non-exempt workspace members (or Universal Core only when run outside an initialized repository).
- Use `-p <crate>` to scope output to one workspace member, `--profile <p>` (repeatable) to preview specific profiles, or `--all` to print every active profile.

## 3. Per-file ownership matrix

All consumer guardrail configuration goes in `Cargo.toml` metadata (`[workspace.metadata.rust-style-guide]`, or `[package.metadata.rust-style-guide]` in single-crate repos), with no extra dotfiles.

| File | Ownership | Behavior |
| --- | --- | --- |
| `Cargo.toml` | Shared (`toml_edit`) | Patches only managed Universal Core lint keys inside `[workspace.lints]` (or `[lints]` in single-crate repos) and ensures `[lints] workspace = true` on non-exempt members. Preserves comments, formatting, and additive consumer lints. |
| `clippy.toml` (root and `async` crates) | 100% generated | Marked `# Managed by cargo-rsg. Do not edit manually.`. Merges Universal Core, active profiles, and project-local additive `disallowed-methods` / `disallowed-names` declared under `[workspace.metadata.rust-style-guide.clippy]`. Stale crate-local files are deleted automatically. |
| `rustfmt.toml` | 100% generated | Derives `style_edition` from the repository's Cargo edition (`"2024"` or `"2021"`). |
| `rust-toolchain.toml` | Shared (`toml_edit`) | Bumps `toolchain.channel` only when older than the embedded baseline (preserving newer pinned stable channels) and ensures `["rustfmt", "clippy"]` in `components`, preserving extra `targets`, `components`, and `profile`. Rejects floating channels (`"stable"`, `"nightly"`). |
| Crate-root profile blocks | Delimited region | Manages `#![deny(...)]` between `// rsg:profile-begin` and `// rsg:profile-end` in `src/lib.rs` (`library` and `async`) and `src/main.rs` (`async` only). Removes empty blocks when profiles are removed. |
| `.github/workflows/*.yml` | Tag ref only | `sync` bumps `juniorsundar/rust-style-guide/.github/workflows/check.yml@v...` tags. `check` verifies tag parity with `Cargo.toml`'s pinned `version`. |
| `deny.toml` and `AGENTS.md` | 100% consumer-owned | Never overwritten or drift-checked by `sync` or `check`. |

## 4. Legacy workspace ratcheting

Large existing workspaces adopt `rust-style-guide` incrementally through an explicit `exempt-crates` allowlist. Because every non-listed member is checked by default, newly created crates are immediately governed by the Universal Core and cannot silently bypass guardrails.

1. Run `cargo rsg init --ratchet` to seed `exempt-crates` in root `Cargo.toml` metadata with an explicit `reason` per legacy crate.

```toml
[workspace.metadata.rust-style-guide]
version = "0.1.0"
exempt-crates = [
  { name = "legacy-parser", reason = "Migrating unwrap() calls in #142" },
]
```

2. Migrate one crate at a time by removing its entry from `exempt-crates`, running `cargo rsg sync`, fixing reported diagnostics, and verifying with `cargo rsg check`.
3. Active `exempt-crates` appear in every `cargo rsg check` audit summary and `cargo rsg contract` header so remaining debt stays visible.

## 5. CI integration

### GitHub Actions reusable workflow

Call the versioned reusable workflow matching your pinned `Cargo.toml` version.

```yaml
name: CI

on:
  pull_request:
  push:
    branches: [main]

jobs:
  rsg:
    uses: juniorsundar/rust-style-guide/.github/workflows/check.yml@v0.1.0
    with:
      # Optional inputs (shown with defaults):
      # working-directory: "."
      # runs-on: "ubuntu-latest"
      # rust-cache: true
      # cargo-deny: "auto"        # runs when deny.toml exists
      # cargo-semver-checks: false
      # cargo-machete: false
```

The reusable workflow resolves the matching release binary with `SHA256SUMS.txt` verification, installs any enabled optional tools, and runs `cargo rsg check --ci`.

### Non-GitHub CI

On GitLab CI, Buildkite, CircleCI, or self-hosted runners, install the pinned `cargo-rsg` release binary (or use the `cargo install --git ... --tag vX.Y.Z --locked` fallback) and run the CI check command.

```bash
cargo rsg check --ci
```
