# Adoption and operations

Back to [README](../README.md) · [Agent contract](../agent-contract.md) · [Philosophy](philosophy.md) · [Deterministic guardrails](guardrails.md) · [Domain profiles](profiles.md)

`cargo-rsg` (invoked as `cargo rsg`) is the single Rust binary that installs, reconciles, verifies, and upgrades `rust-style-guide` across single-crate repositories and multi-crate workspaces. The Universal Core requires zero third-party `cargo-*` tools beyond the pinned `rust-toolchain.toml` components (`cargo`, `rustc`, `clippy`, `rustfmt`, `rustdoc`) and `cargo-rsg`.

## 1. Installing `cargo-rsg`

### Prebuilt static releases

Tagged releases on `juniorsundar/rust-style-guide` publish prebuilt archives and `SHA256SUMS.txt` for two Linux targets. There are no macOS or Windows archives.

- `x86_64-unknown-linux-musl`
- `aarch64-unknown-linux-musl`

Download the archive matching your platform and target version `vX.Y.Z` from GitHub Releases, verify its checksum against `SHA256SUMS.txt`, and place `cargo-rsg` on your `PATH`.

### Source fallback

On macOS, other platforms, or when building from source, install the tagged release directly with Cargo.

```bash
cargo install --git https://github.com/juniorsundar/rust-style-guide --tag v0.2.0 --locked cargo-rsg
```

## 2. Subcommands

### `cargo rsg init`

Onboard a fresh or existing repository (single-crate or workspace).

```text
cargo rsg init [--profile <library|async>]... [--ratchet] [--with-deny]
```

- Writes pinned baseline metadata (`version = "X.Y.Z"`) into `Cargo.toml` and generates or reconciles managed config files.
- `--profile <p>` (repeatable) opts the crate into Domain Profiles. In a workspace it applies to every member.
- `--ratchet` adds every existing workspace member to `exempt-crates` with a placeholder reason (see [Legacy workspace ratcheting](#5-legacy-workspace-ratcheting)). In a workspace, `--ratchet` leaves member profiles unset even when you pass `--profile`.
- `--with-deny` scaffolds a starter consumer-owned `deny.toml` once.
- Prints a short snippet to paste into `AGENTS.md` pointing to `cargo rsg contract`, `cargo rsg check`, and `cargo rsg sync`.
- Does not set `publish`. A crate with a library target fails `cargo rsg check` until you add `publish = false` or `publish = true` to its `[package]` table.

### `cargo rsg sync`

Idempotently upgrade and reconcile managed files after installing a new `cargo-rsg` release or editing `[package.metadata.rust-style-guide] profiles`.

```text
cargo rsg sync [--dry-run] [--allow-dirty]
```

- Upgrades the pinned `version` in `Cargo.toml` to the installed `cargo-rsg` version.
- Reconciles `[workspace.lints]` / `[lints]`, `clippy.toml` (root and merged `async` crate-local), `rustfmt.toml`, `rust-toolchain.toml`, and crate-root `rsg:profile-begin`/`end` blocks.
- Deletes stale managed crate-local `clippy.toml` files and empty profile blocks when profiles are removed.
- Bumps any `juniorsundar/rust-style-guide/.github/workflows/check.yml@v...` reference under `.github/workflows/`.
- Adds and updates managed lints. It does not remove any.
- Refuses to modify managed files with uncommitted git changes unless `--allow-dirty` is passed. Use `--dry-run` to preview changes.

### `cargo rsg check`

Run every Universal Core and active Domain Profile check, fastest first.

```text
cargo rsg check [--quick] [--ci] [--fail-fast] [--format json] [--diff-base <ref>]
```

The command runs these stages in order and exits non-zero if any of them reports an error.

1. `cargo-rsg`'s own checks of configs, profiles, manifests, and source files
2. `cargo fmt --all --check`
3. `cargo clippy --workspace --all-targets -- -D warnings`, then the [extra Clippy passes](#extra-clippy-passes) and the [`library` feature matrix](profiles.md#library)
4. `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items`
5. `cargo test --workspace`, which includes documentation tests
6. Under `--ci` only, `cargo-deny`, `cargo-semver-checks`, and `cargo-machete`

A suppression and `exempt-crates` audit summary always runs last. It is reported as stage 6, or stage 7 under `--ci`. Stage 5 is skipped when stage 3 fails.

| Flag | Effect |
| --- | --- |
| `--quick` | Runs stages 1 to 3 and the audit for fast inner-loop iteration, without the extra Clippy passes or the feature matrix, and prints a banner saying that the result is not final. With `--ci`, the optional tools still run. |
| `--ci` | Adds `--locked` to every Clippy, rustdoc, and test command and runs the [optional tools](#optional-tools-under---ci). |
| `--fail-fast` | Skips the remaining stages after the first failure. The audit still runs. |
| `--format json` | Emits machine-readable JSON output. |
| `--diff-base <ref>` | Adds an informational list of workspace crates touched relative to `<ref>`. |

`check` also prints large-file hints, for production code only. A hint does not fail the check. See [informational signals](guardrails.md#7-informational-signals-and-explicit-exclusions) for the threshold.

#### Optional tools under `--ci`

- `cargo-deny` is required once the root or a non-exempt member has a `deny.toml`. See [Dependency policy](#dependency-policy-with-denytoml).
- `cargo-semver-checks` runs when installed, for each non-exempt, publishable crate with the `library` profile, and a reported problem fails the check. When it is not installed, the check still passes and prints an advisory note naming the crates it did not check.
- `cargo-machete` runs when installed and is advisory only.

### `cargo rsg contract`

Print the agent contract, without network access. The output covers the repository's active Domain Profiles, names the workspace crates each profile applies to, and lists any `exempt-crates`. Relative Markdown links are removed.

```text
cargo rsg contract [-p <crate>] [--profile <p>] [--all]
```

- Defaults to the union of active profiles across non-exempt workspace members (or Universal Core only when run outside an initialized repository).
- Use `-p <crate>` to scope output to one workspace member, `--profile <p>` (repeatable) to preview specific profiles, or `--all` to print every profile whether or not a crate uses it.

## 3. Configuration

Configure `cargo-rsg` in `Cargo.toml` metadata. It has no config file of its own. Workspaces use `[workspace.metadata.rust-style-guide]` in the root manifest. Single-crate repositories use `[package.metadata.rust-style-guide]`. Domain Profiles are always declared per package.

| Key | Value |
| --- | --- |
| `version` | The pinned `cargo-rsg` version. `check` reports an error when the installed version differs. |
| `exempt-crates` | `{ name, reason }` entries for [crates not yet migrated](#5-legacy-workspace-ratcheting). |
| `generated-paths` | Workspace-relative paths of checked-in generated code. |
| `allow-default-features` | Dependency names that may keep default features on. |
| `allow-ignored-tests` | Test names that may carry `#[ignore]`. |
| `allow-dyn-trait` | `{ path, reason }` entries exempt from [`ast.no-dyn-trait`](guardrails.md#restricted-types-and-parameters). |
| `clippy.disallowed-methods`, `clippy.disallowed-names` | Project bans added to every generated `clippy.toml`. |
| `clippy-checks` | [Extra Clippy passes](#extra-clippy-passes). |
| `profiles` (package) | Domain Profiles for that package, such as `["library"]`. |

```toml
[workspace.metadata.rust-style-guide]
version = "0.2.0"
generated-paths = ["crates/api/src/proto.rs"]
allow-default-features = ["clap"]
allow-ignored-tests = ["charges_a_real_card"]
allow-dyn-trait = [
  { path = "crates/app/src/logging.rs", reason = "log::set_boxed_logger takes Box<dyn Log>" },
]

[workspace.metadata.rust-style-guide.clippy]
disallowed-names = ["scratch"]
disallowed-methods = [
  { path = "std::process::abort", reason = "return an error so destructors run" },
]
```

Run `cargo rsg sync` after changing the `clippy` table or `profiles`, because both feed generated files.

### Extra Clippy passes

The default Clippy pass builds the whole workspace with Cargo's unified features. Declare `clippy-checks` for the builds it misses. The [crates Judgment Rules](rules/crates-and-workspaces.md#clippy-checks-entries) say when.

```toml
# Lint one package on its own, without its default features.
[[workspace.metadata.rust-style-guide.clippy-checks]]
package = "billing"
no-default-features = true

# Lint the workspace's library and binary targets without default features.
[[workspace.metadata.rust-style-guide.clippy-checks]]
all-targets = false
no-default-features = true
```

| Field | Default | Meaning |
| --- | --- | --- |
| `package` | whole workspace | The member to lint. |
| `all-targets` | `true` | Pass `--all-targets`. |
| `no-default-features` | `false` | Pass `--no-default-features`. |
| `all-features` | `false` | Pass `--all-features`. |
| `features` | `[]` | Pass `--features`. |

Each entry runs in stage 3 with `-D warnings`, plus `--locked` under `--ci`, and `--quick` skips them all. An entry for an exempt package is skipped. While any crate is exempt, the remaining entries pass `--no-deps`, and workspace-wide entries leave exempt crates out. `check` rejects an unknown package, `all-features` combined with `no-default-features` or `features`, and a misspelled key.

### Dependency policy with `deny.toml`

You write and maintain `deny.toml` yourself. Only `--ci` reads it, and `cargo-deny` must be installed once the root or a non-exempt member has one.

- A root `deny.toml` runs as `cargo-deny check`.
- A `deny.toml` in a non-exempt member directory other than the root is run against that member only. Only the check tables it declares are run (`[advisories]`, `[bans]`, `[licenses]`, `[sources]`). It must declare at least one.

A crate-local file can set a rule for one crate, such as keeping a UI toolkit out of a shared model crate.

```toml
# crates/client-models/deny.toml
[bans]
deny = [{ crate = "gpui" }]
```

## 4. Per-file ownership matrix

| File | Ownership | Behavior |
| --- | --- | --- |
| `Cargo.toml` | Shared (`toml_edit`) | Sets the version pin, patches the managed Universal Core lint keys inside `[workspace.lints]` (or `[lints]` in single-crate repos), and ensures `[lints] workspace = true` on non-exempt members. Preserves comments, formatting, and additive consumer lints. |
| `clippy.toml` (root and `async` crates) | 100% generated | Marked `# Managed by cargo-rsg. Do not edit manually.`. Merges Universal Core, active profiles, and project-local additive `disallowed-methods` / `disallowed-names` declared in metadata. Stale crate-local files are deleted automatically. |
| `rustfmt.toml` | 100% generated | Derives `style_edition` from the repository's Cargo edition (`"2024"` or `"2021"`). |
| `rust-toolchain.toml` | Shared (`toml_edit`) | `sync` raises `toolchain.channel` when it is older than the embedded baseline or floating (`"stable"`, `"nightly"`), keeps newer pinned stable channels, and ensures `["rustfmt", "clippy"]` in `components`, preserving extra `targets`, `components`, and `profile`. |
| Crate-root profile blocks | Delimited region | Manages `#![deny(...)]` between `// rsg:profile-begin` and `// rsg:profile-end` in library roots (`library` and `async`) and binary roots (`async` only). Removes empty blocks when profiles are removed. |
| `.github/workflows/*.yml` | Tag ref only | `sync` bumps `juniorsundar/rust-style-guide/.github/workflows/check.yml@v...` tags. `check` verifies tag parity with `Cargo.toml`'s pinned `version`. |
| `deny.toml` and `AGENTS.md` | 100% consumer-owned | `sync` does not overwrite them, and `check` does not compare them with a baseline. |

## 5. Legacy workspace ratcheting

Large existing workspaces adopt `rust-style-guide` one crate at a time by listing the others in `exempt-crates`. Every member that is not listed is checked, so a new crate has to follow the Universal Core from the start.

1. Run `cargo rsg init --ratchet` to seed `exempt-crates` in root `Cargo.toml` metadata, one entry per member. Replace each placeholder `reason` with a real one.

```toml
[workspace.metadata.rust-style-guide]
version = "0.2.0"
exempt-crates = [
  { name = "legacy-parser", reason = "Migrating unwrap() calls in #142" },
]
```

2. Migrate one crate at a time by removing its entry from `exempt-crates`, declaring its Domain Profiles and `publish` setting, running `cargo rsg sync`, fixing reported diagnostics, and verifying with `cargo rsg check`.
3. Active `exempt-crates` appear in every `cargo rsg check` audit summary and `cargo rsg contract` header, so you can see what is left to migrate.

An exempt crate is treated as follows.

- `cargo-rsg`'s crate-level rules, formatting, Clippy, rustdoc, the extra Clippy passes, the feature matrix, its crate-local `deny.toml`, and `cargo-semver-checks` skip it.
- Clippy and rustdoc run with `--no-deps`, so a migrated crate that depends on it does not lint it.
- Its tests still run, and its suppressions are counted separately in the audit.
- If every member is exempt, stages 2 to 4 are skipped.

`sync` and `init` leave an existing `[lints] workspace = true` on an exempt crate. The workspace's `rustc` `deny` lints then still apply when it compiles, so `check` prints an advisory note. You can remove the line until you migrate the crate, and `sync` restores it.

## 6. Upgrading to v0.2.0

v0.2.0 adds rules that reject code v0.1.0 accepted. Commit your work first, then follow these steps.

1. Install the new `cargo-rsg` and run `cargo rsg sync`. It updates the version pin and workflow tags and adds the `wildcard_enum_match_arm` and `clone_on_ref_ptr` lints.
2. Delete the `let_underscore_must_use = "deny"` line from `[workspace.lints.clippy]` (or `[lints.clippy]`). The lint left the Universal Core, and `sync` does not remove it.
3. Set `publish = false` or `publish = true` on every crate with a library target.
4. Add the `async` profile to crates whose production code is async, then run `cargo rsg sync` again.
5. Run `cargo rsg check` and fix what it reports.

Expect new findings from these changes.

- The [type and parameter restrictions](guardrails.md#restricted-types-and-parameters) for `dyn`, `Result<_, String>`, `bool` parameters, and `impl Into<PathBuf>`.
- Files outside `src/`, `tests/`, `benches/`, and `examples/` are now checked, and code that a library or binary compiles counts as production code in any directory.
- Suppressions and `ignore` inside `cfg_attr` or written as raw identifiers are now seen.
- Every production [discard](guardrails.md#discards-and-test-branches) needs a `//` comment saying why, and discarding through `.ok()` is rejected.
- Production code may not behave differently under test.
- The `library` feature matrix runs Clippy where it used to run `cargo check`.
- `--ci` now runs crate-local `deny.toml` files.

A large workspace can list crates in `exempt-crates` and migrate them one at a time.

## 7. CI integration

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
    uses: juniorsundar/rust-style-guide/.github/workflows/check.yml@v0.2.0
    with:
      # Optional inputs (shown with defaults):
      # working-directory: "."
      # runs-on: "ubuntu-latest"
      # rust-cache: true
      # cargo-deny: "auto"        # installed when a deny.toml exists
      # cargo-semver-checks: false  # set true for published libraries
      # cargo-machete: false
```

The reusable workflow resolves the matching release binary with `SHA256SUMS.txt` verification, installs the enabled optional tools, and runs `cargo rsg check --ci`. It needs a Linux runner, because releases contain only Linux binaries.

### Non-GitHub CI

On GitLab CI, Buildkite, CircleCI, or self-hosted Linux runners, install the pinned `cargo-rsg` release binary. This example is for `x86_64`.

```bash
set -euo pipefail
tag="v0.2.0"
archive="cargo-rsg-${tag}-x86_64-unknown-linux-musl.tar.gz"
url="https://github.com/juniorsundar/rust-style-guide/releases/download/${tag}"

curl -fsSLO "${url}/${archive}"
curl -fsSLO "${url}/SHA256SUMS.txt"
grep "  ${archive}\$" SHA256SUMS.txt | sha256sum -c -
tar -xzf "${archive}" cargo-rsg
install -D cargo-rsg "${HOME}/.local/bin/cargo-rsg"
export PATH="${HOME}/.local/bin:${PATH}"
```

Then run the CI check.

```bash
cargo rsg check --ci
```

### Nix and custom CI composition

`rust-style-guide` is not a Nix flake. These steps combine it with a Nix development shell or a larger pipeline.

- Read the toolchain from `rust-toolchain.toml` in both Nix (with `fenix` or `rust-overlay`) and rustup, so there is one place to pin it. Add `cargo-rsg` to the shell from the static Linux release archive or by building the tag, plus `cargo-deny` if you have a `deny.toml`.
- Call `cargo rsg check --ci` directly from your own workflow when you need native or Nix dependencies, or jobs that run only for changed paths behind one required status job.
- Keep checks specific to your product, such as script linters, protocol and golden tests, `nix flake check`, and scheduled `cargo audit`, as separate jobs beside `cargo rsg check`.
