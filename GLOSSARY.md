# Zetik

Zetik is an industrial labeling, GS1 compliance, and post-quantum secure edge-printing platform designed for autonomous and air-gapped factories.

## Language

### Air-Gap Diagnostics & Support

**Flight Recorder**:
A bounded local circular buffer (50 MB, up to 1,000 recent transactions) that continuously captures diagnostic telemetry for offline incident reproduction.
_Avoid_: black box log, debug dump

**PII Scrubber**:
A geometry-preserving redaction pass that replaces sensitive variable payloads with same-length placeholder characters while keeping GS1 Application Identifiers and `0x1D`/FNC1 separators intact.
_Avoid_: anonymizer, masker

**Air-Gap Diagnostic Bundle**:
An encrypted `.zdiag` archive exported from the Flight Recorder for offline support replay without network connectivity.
_Avoid_: crash dump, support archive

**Signed Configuration Patch**:
A cold-signed `.zfix` artifact carrying a human-reviewable declarative configuration diff applied only after visual confirmation.
_Avoid_: hotfix, binary patch

### Offline Licensing

**Offline PQC License**:
A post-quantum signed `.zlic` token authorizing commercial Pro or Enterprise capabilities for a site or fleet with a 30-day non-blocking grace period.
_Avoid_: activation key, dongle

**License Delegation Certificate**:
A cold-signed authorization binding an operational `Ed25519 + ML-DSA-87` License Authority key to the pinned offline Zetik Cold Root for a bounded validity window.
_Avoid_: intermediate CA, license root

**Hardware Fingerprint**:
A short, human-readable node identifier (`NODE-XXXX-XXXX-XXXX`) derived from a stable site or appliance identity and bound inside an Offline PQC License.
_Avoid_: machine hash, MAC lock

**Fountain Code Frame**:
A self-describing Base45-encoded QR payload representing either a systematic slice or an XOR repair combination of an Offline PQC License for optical air-gap activation.
_Avoid_: QR chunk, barcode packet
