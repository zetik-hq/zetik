# Zetik — Repository Initialization, CLA Governance & Branch Protection Design

This document captures the architectural and governance decisions made during the initial `grill-with-ui` session for `zetik-hq/zetik` and `zetik-hq/.github`, covering repository visibility, Dual-License CLA automation, `main` branch protection, CI/CD required checks, and the public TDD seams of `zetik-crypto` (Epic 1.1).

## Terms

- **Open Core Boundary**: Strict compile-time and dependency separation between `AGPL-3.0-only` community crates (`crates/zetik-*`, `relay/zetik-relay`) and commercial crates (`crates/enterprise/*`). Avoid: _mixed crate_, _optional AGPL_.
- **Dual-License CLA**: Contributor License Agreement granting `zetik-hq` rights to distribute contributions under both `GNU AGPL-3.0-only` (Zetik Community) and Zetik Pro / Enterprise commercial licenses. Avoid: _DCO only_, _MIT waiver_.
- **CLA Ledger Branch**: Dedicated unprotected orphan Git branch (`cla-signatures`) storing append-only JSON records of signed CLAs without relaxing `main` branch protection. Avoid: _committing signatures to main_.

## Why

Zetik starts from a clean repository with zero technical debt and strict non-negotiable invariants (Open Core separation, pure Rust `musl`/`wasm32` targets, hybrid post-quantum cryptography, zero external runtime cloud calls, `i64` micrometer geometry). Establishing locked-down contributor governance, automated Dual-License CLA verification, branch protection, and a zero-tolerance CI pipeline on Day 1 ensures every single commit and pull request—starting with Epic 1.1—is verified against those invariants automatically.

## Locked Decisions

### 1. Repository Visibility (`zetik-hq/zetik`) — Public from Day 1

**Decision:** Create `zetik-hq/zetik` as a **public** repository under `GNU AGPL-3.0-only` immediately.

| Option | UX | Correctness | Risk | Cost |
| --- | --- | --- | --- | --- |
| **A. Public from Day 1** | good | good | mixed | good |
| B. Temporarily private | mixed | poor | good | mixed |

- **Why A won:** Verified against the GitHub API that `zetik-hq` runs on the GitHub Free organization plan (`filled_seats: 1`). On GitHub Free, branch protection Rulesets, `CODEOWNERS` enforcement, and unlimited open-source Actions minutes are available only on public repositories. Its weakest axis is `risk`: once public and indexed, commit history and author identity are irreversible, which assumes prior employment-contract hygiene per Document 10.
- **Why B lost:** On GitHub Free, a private organization repository blocks branch protection API configuration (403 upgrade required) and caps GitHub Actions at 2,000 minutes/month, undermining Day 1 CI and governance guarantees.

### 2. CLA Bot Engine & Signature Storage — Native `actions/github-script` + Orphan `cla-signatures` Branch

**Decision:** Implement an auditable native GitHub Actions workflow (`.github/workflows/cla.yml`) using `actions/github-script@v7`, storing append-only JSON signature records in `signatures/cla-v1.json` on an unprotected orphan branch `cla-signatures` inside `zetik-hq/zetik`, using only the built-in `GITHUB_TOKEN`.

| Option | UX | Correctness | Risk | Cost |
| --- | --- | --- | --- | --- |
| **A. Native `actions/github-script` + `cla-signatures` branch** | good | good | good | good |
| B. `contributor-assistant/github-action@v2.6.1` (pinned SHA) | good | mixed | poor | good |
| C. Community fork (`manaflow-ai/cla-github-action`) + `zetik-hq/.github` | mixed | good | mixed | mixed |
| D. GitHub App `github.com/apps/cla-bot` + `.clabot` | mixed | mixed | mixed | good |

- **Why A won:** Best or tied on every axis: zero archived third-party dependency, zero PAT (`PERSONAL_ACCESS_TOKEN`) secret rotation, full control over the Dual-License CLA comment phrase and dynamic `SHA-256` verification of `CLA.md`, and safe `pull_request_target` + `issue_comment` handling without ever checking out untrusted PR code. Emits Commit Status context `cla-check` on the PR head SHA from both PR events and comment events.
- **Why B lost:** Verified via GitHub API that `contributor-assistant/github-action` (`v2.6.1`) was archived read-only on 2026-03-23 and is exposed to legacy Node runtime deprecations.
- **Why C lost:** Storing signatures in a separate repository (`zetik-hq/.github`) requires provisioning and rotating a manual PAT secret (`PERSONAL_ACCESS_TOKEN`).
- **Why D lost:** Verified via GitHub API and source inspection of `ColinEberhardt/cla-bot`: the app has `contents: read` only and cannot record signatures from PR comments; it only checks a manually edited `.clabot` list or an external signing server.

### 3. `main` Branch Protection Strategy (Solo Founder Phase) — Ruleset with 1 CODEOWNERS Review + Admin Bypass

**Decision:** Enforce a GitHub Ruleset on `main` requiring pull requests, linear history (Squash-only merges), no force-push or branch deletion, 1 approving review with `CODEOWNERS` enforcement, all 7 CI/governance status checks, and Repository Admin (`actor_id: 5`) bypass enabled for solo founder `@mpiton`.

| Option | UX | Correctness | Risk | Cost |
| --- | --- | --- | --- | --- |
| **A. 1 CODEOWNERS review + Admin bypass, Squash-only, all checks** | good | good | mixed | good |
| B. 0 reviews + `enforce_admins: true`, Squash-only, all checks | good | mixed | mixed | good |
| C. 1 review + `enforce_admins: true` | poor | good | good | mixed |

- **Why A won:** GitHub forbids approving one's own PR. With Ruleset bypass for Org/Repo Admin, every external contributor is strictly blocked without `CODEOWNERS` review, CLA signature, and green CI, while the solo founder still works via PRs and linear Squash history without maintaining a second dummy account. Its weakest axis is `risk`: an admin could accidentally bypass a red check if careless; this will be hardened by removing bypass once a second maintainer joins.
- **Why B lost:** Setting required reviews to `0` fails to enforce `CODEOWNERS` review on sensitive paths (`crates/zetik-crypto/**`, `crates/enterprise/**`, `.github/**`).
- **Why C lost:** Locks out the solo founder from merging their own PRs without a second GitHub account.

### 4. Required CI Checks & Bootstrap-to-PR #1 Sequence — Bootstrap `main`, Lock Ruleset, Deliver Epic 1.1 via PR #1

**Decision:** Push a clean initial bootstrap commit to `main` (monorepo skeleton, governance, CLA workflow, CI pipeline, `PROGRESS.md`), create the orphan `cla-signatures` branch, activate the `main` Ruleset requiring all 7 checks (`rust-lint`, `rust-test`, `policy-and-boundary`, `cross-compile`, `frontend`, `pr-hygiene`, `cla-check`), and deliver Epic 1.1 (`zetik-crypto`) via **PR #1** (`feat(crypto): ...`).

| Option | UX | Correctness | Risk | Cost |
| --- | --- | --- | --- | --- |
| **A. Bootstrap `main`, activate Ruleset, deliver Epic 1.1 via PR #1** | good | good | good | good |
| B. Push bootstrap + Epic 1.1 directly to `main`, activate Ruleset after | good | mixed | mixed | good |

- **Why A won:** Best or tied on every axis: live-tests the entire PR pipeline (CLA comment signing, Conventional Commits validation, open-source `gitleaks` scanning, `cargo-deny`, Open Core boundary verification, `musl` + `wasm32` cross-compilation, frontend lint/typecheck) on Day 1.
- **Why B lost:** Leaves PR-only triggers (`pr-hygiene`, `cla.yml` comment signing) untested until a later PR.

### 5. `zetik-crypto` TDD Public Seams & Pure-Rust Crates — 6 Confirmed Seams (Reserve `SecP384r1` Suite ID)

**Decision:** Test and implement 6 public seams in `crates/zetik-crypto` using pure-Rust RustCrypto crates (`ml-dsa`, `ml-kem`, `slh-dsa`, `ed25519-dalek`, `x25519-dalek`, `aes-gcm`, `sha2`, `tiny-keccak`), reserving `SuiteId::SecP384r1MlKem1024Aes256Gcm` (`0x13`) for Milestone 3 without adding `p384` in Epic 1.1.

| Option | UX | Correctness | Risk | Cost |
| --- | --- | --- | --- | --- |
| **A. 6 seams with `X25519 + ML-KEM-768/1024`, reserve `0x13`** | good | good | good | good |
| B. Include `SecP384r1 + ML-KEM-1024` (`p384`) in Epic 1.1 | good | good | good | mixed |

- **Why A won:** Best or tied on every axis: delivers 100% of Epic 1.1 (`00.2`) and keeps the Wasm bundle and dependency surface minimal while reserving the CNSA 2.0 `SuiteId` byte (`0x13`) for a backwards-compatible Milestone 3 addition.
- **Why B lost:** Adds an extra elliptic-curve dependency (`p384`) before Milestone 3 without being required by Milestone 1.

## Routine Choices

- **Repository & Org Setup (`github-init`)**: Created both `zetik-hq/zetik` and `zetik-hq/.github` (org profile README + community health defaults), applied the 32 categorized `github-init` labels, enabled Discussions and Private Vulnerability Reporting, disabled Wiki and Projects, configured `security@zetik.io` and `CODEOWNERS` (`@mpiton`), and set Squash-only merges with automatic branch deletion.

## Verified Facts

- `zetik-hq` GitHub organization is on the `free` plan (`filled_seats: 1`).
- `contributor-assistant/github-action` (`v2.6.1`) was archived read-only on `2026-03-23`.
- `github.com/apps/cla-bot` (`ColinEberhardt/cla-bot`) is active (`updated_at: 2026-10-02`) with `contents: read`, `pull_requests: write`, `statuses: write`, and verifies a static `.clabot` list or external webhook rather than recording PR comment signatures.
- Pure-Rust RustCrypto crates (`ml-dsa 0.1.2`, `ml-kem 0.3.4`, `slh-dsa 0.2.0`, `ed25519-dalek 3.0.0`, `x25519-dalek 3.0.0`, `aes-gcm 0.11.1`, `sha2 0.11.3`, `tiny-keccak 2.0.2`) unify cleanly on `rand_core 0.10`, `signature 3`, `hybrid-array 0.4`, `getrandom 0.4`, and `zeroize 1`.
- `gitleaks/gitleaks-action` requires a paid `GITLEAKS_LICENSE` on GitHub organization repositories, so `pr-hygiene.yml` runs the open-source MIT-licensed `gitleaks` CLI binary directly.

## Risks

- **Solo-admin bypass**: While `@mpiton` is the sole maintainer, admin bypass is enabled on `main` to work around GitHub's no-self-approval rule. Remove admin bypass as soon as a second maintainer joins.
- **Public visibility**: Commits and contributor metadata are immediately public on GitHub.

## Deferred

- **`SecP384r1 + ML-KEM-1024` implementation**: Deferred to Milestone 3 (CNSA 2.0 Defense/OIV profile); `SuiteId` `0x13` is reserved now so wire formats remain backwards-compatible.
- **Multi-repo shared CLA workflow**: If additional community repos are created under `zetik-hq`, promote `.github/workflows/cla.yml` to a reusable workflow in `zetik-hq/.github`.

## Open Threads

None — all branches settled.
