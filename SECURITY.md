# Security Policy

## Supported Versions

Zetik follows [Semantic Versioning 2.0.0](https://semver.org/) for `v1.x` General Availability (GA) releases. Security fixes are developed on `main` and backported to supported release branches according to the matrix below:

| Release Line | Status | Support & Security Backport Window |
| --- | --- | --- |
| `v1.0.x` (latest `v1.x` minor) | Supported (GA) | Active bug fixes and all security advisories |
| Previous `v1.(x-1).y` minor | Security backports | High and critical security fixes backported for **6 months** after the next `v1.x` minor release |
| `v1.0.0-rc.*` / pre-1.0 (`0.x`) | Unsupported | Upgrade to the latest `v1.x` GA release |

Enterprise deployments operating under an active support agreement receive coordinated private security advisories prior to public disclosure and air-gapped `.zfix` / `.zos` remediation bundles where applicable.

## Reporting a Vulnerability

Please **do not** open public GitHub issues, pull requests, or discussions for security vulnerabilities.

Instead, report vulnerabilities privately via one of the following channels:

1. **GitHub Private Vulnerability Reporting** (preferred): Open the **Security** tab of `zetik-hq/zetik` and click **Report a vulnerability**.
2. **Email**: `security@zetik.io`

Include affected version(s), component or crate name, reproduction steps or proof-of-concept, and impact assessment.

## Scope of Particular Interest

- Cryptographic flaws, side-channel leaks, domain-separation bugs, or signature/KEM bypasses in `crates/zetik-crypto`
- Air-Gap artifact parsing or cryptographic validation issues (`.zlic`, `.zdiag`, `.zfix`, `.zos`, `.zdr`)
- Remote support tunnel isolation or Kill Switch bypasses in `crates/zetik-assist` and `relay/zetik-relay`
- Production fail-closed startup guards, HTTP rate limiting, header hardening, session/CSRF/TOTP enforcement, or RBAC bypasses in `crates/zetik-http-guard` and server daemons
- Sandbox escapes or untrusted input handling in `crates/zetik-expr`, `crates/zetik-gs1`, `crates/zetik-migrate`, or `crates/zetik-edge`
- Secret leakage, Open Core boundary regressions, or CI/workflow injection in `.github/workflows/`

## Response Targets

- **Acknowledgement**: within 48 hours
- **Initial triage & severity assessment**: within 5 business days
- **Remediation & coordinated disclosure**: targeted within 30 days for high/critical issues

For operational containment, key compromise response, and 21 CFR Part 11 / NIS2 incident procedures, see [docs/ops/incident-response-compliance.md](docs/ops/incident-response-compliance.md).

## Offline Cold Root Release Verification

Every official Zetik GA release is sealed offline by the air-gapped Cold Root (`Ed25519 + SLH-DSA-SHA2-256s`, `Domain::ColdRelease`) and accompanied by sorted `SHA512SUMS`, the Cold Root public key bundle, and a detached composite signature. Never deploy release artifacts on air-gapped or regulated systems without verifying both the digest manifest and the Cold Root signature offline:

1. **Verify the Cold Root public key fingerprint** against the out-of-band SHA-512 fingerprint published on the Zetik Download Center and in your internal qualification records (see [docs/ops/cold-root-ceremony.md](docs/ops/cold-root-ceremony.md)).
2. **Verify `SHA512SUMS` and the Cold Root signature offline** using `zetik-image verify-release`:

   ```bash
   zetik-image verify-release \
     --release-dir ./zetik-v1.0.0-artifacts \
     --cold-root-pub ./cold-root.pub
   ```

   This verifies every artifact digest in `SHA512SUMS` and checks both the classical `Ed25519` and post-quantum `SLH-DSA-SHA2-256s` components under `Domain::ColdRelease`.
3. **Verify standalone `SHA512SUMS` digests** (optional belt-and-suspenders check on any Linux host):

   ```bash
   (cd ./zetik-v1.0.0-artifacts && sha512sum -c SHA512SUMS)
   ```

4. **Verify immutable Zetik OS Appliance bundles (`.zos`) offline** before staging an A/B root slot update:

   ```bash
   zetik-image verify-zos \
     --bundle ./zetik-os-community-1.0.0-x86_64.zos \
     --cold-root-pub ./cold-root.pub
   ```

5. **Verify GitHub SLSA Build Provenance attestations** (for public Community release artifacts and the `ghcr.io/zetik-hq/zetik-relay` OCI image when online):

   ```bash
   gh attestation verify ./zetik-edge-1.0.0-x86_64-linux-musl.tar.zst \
     --repo zetik-hq/zetik
   ```
