set shell := ["bash", "--norc", "-eu", "-o", "pipefail", "-c"]
set windows-shell := ["powershell.exe", "-NoLogo", "-Command"]

import? "just.local.just"

# List the available commands.
default:
    @just --list --unsorted

alias help := default

# Build the frontend before compiling the desktop app.
frontend:
    bun run build

# Format every Rust target.
fmt *args:
    cargo +nightly fmt --all {{args}}

# Check all Rust targets.
check *args:
    cargo xcheck {{args}}

# Run Clippy on all Rust targets.
lint *args:
    cargo xclippy {{args}} -- -D warnings

# Run unit and integration tests.
test *args: frontend
    cargo nextest run --workspace --all-targets --all-features {{args}}

# Run documentation tests.
test-doc *args: frontend
    cargo test --workspace --all-features --doc {{args}}

# Run the Rust test suite, including documentation tests.
test-all *args: (test args) (test-doc args)

# Build the Rust API documentation.
doc *args:
    cargo xdoc {{args}}

# Run the frontend and workspace checks, including the release tools.
ci: frontend check lint test-all doc
    bun lint
    bun test

# Measure test coverage.
coverage *args: frontend
    cargo llvm-cov --workspace --all-targets --all-features {{args}}

# Check dependency advisories and licenses.
audit:
    cargo audit
    cargo deny check

# Find unused dependencies.
deadcode:
    cargo machete
    cargo +nightly udeps --workspace --all-targets --all-features

# Check each feature combination.
hack:
    cargo hack check --workspace --all-targets --feature-powerset

# Update dependency requirements.
upgrade *args:
    cargo upgrade {{args}}

# Refresh the Cargo lockfile.
update *args:
    cargo update {{args}}

# List available dependency updates.
outdated:
    cargo outdated --workspace

# Run mutation tests using the Rust workspace configuration.
mutants *args: frontend
    cargo mutants --test-tool=nextest --all-features {{args}}

# Build release binaries for the requested target.
cross *args: frontend
    cargo zigbuild --workspace --all-features --release {{args}}
