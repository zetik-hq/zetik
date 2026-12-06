# Security Policy

## Supported Versions

Zetik is currently in active pre-1.0 development on the `main` branch. Security fixes are applied directly to `main` and all supported release branches once tagged.

## Reporting a Vulnerability

Please **do not** open public GitHub issues, pull requests, or discussions for security vulnerabilities.

Instead, report vulnerabilities privately via one of the following channels:

1. **GitHub Private Vulnerability Reporting** (preferred): Go to the **Security** tab of `zetik-hq/zetik` and click **Report a vulnerability**.
2. **Email**: `security@zetik.io`

## Scope of Particular Interest

- Cryptographic flaws, side-channel leaks, domain-separation bugs, or signature/KEM bypasses in `crates/zetik-crypto`
- Air-Gap artifact parsing or cryptographic validation issues (`.zlic`, `.zdiag`, `.zfix`)
- Remote support tunnel isolation or Kill Switch bypasses in `crates/zetik-assist` and `relay/zetik-relay`
- Sandbox escapes or untrusted input handling in `zetik-expr`, `zetik-gs1`, `zetik-migrate`, or `zetik-edge`
- Secret leakage or CI/workflow injection in `.github/workflows/`

## Response Targets

- **Acknowledgement**: within 48 hours
- **Initial triage & severity assessment**: within 5 business days
- **Remediation & coordinated disclosure**: targeted within 30 days for high/critical issues
