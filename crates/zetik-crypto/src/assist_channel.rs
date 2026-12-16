//! Inner post-quantum mutually authenticated E2E channel for `zetik-assist`.
//!
//! Combines ephemeral `X25519 + ML-KEM-768` hybrid key exchange, mutual authentication via
//! `Ed25519 + ML-DSA-65` composite signatures, and replay-protected `AES-256-GCM` stream
//! encryption with explicit RAM key zeroization.

// Rust guideline compliant 2026-12-08

use core::fmt::{Debug, Formatter};

use ed25519_dalek::{Signer as _, SigningKey as Ed25519SigningKey};
use subtle::ConstantTimeEq as _;
use tiny_keccak::{Hasher as _, Kmac};
use zeroize::{Zeroize as _, Zeroizing};

use crate::envelope::{
    HybridDecapsulationKey, HybridEncapsulationKey, HybridEnvelope, SymmetricKey, decrypt_aead,
    encrypt_aead,
};
use crate::error::CryptoError;
use crate::signature::{CompositeSignature, CompositeSigningKey, CompositeVerifyingKey};
use crate::suite::{Domain, SuiteId, frame_domain_message};

/// Wire protocol version for the inner `zetik-assist` E2E handshake.
const ASSIST_PROTOCOL_VERSION: u8 = 0x01;
/// Byte length of per-peer handshake random nonces (256 bits).
const NONCE_LEN: usize = 32;
/// Byte length of the encapsulated master secret seed (256 bits).
const MASTER_SECRET_LEN: usize = 32;
/// Byte length of the per-direction AES-GCM 96-bit nonce salt prefix.
const STREAM_SALT_LEN: usize = 4;
/// Byte length of the 64-bit monotonic frame sequence header.
const FRAME_SEQ_LEN: usize = 8;
/// KMAC256 customization label for session transcript hashing.
const TRANSCRIPT_KMAC_CUSTOM: &[u8] = b"ZTK-ASSIST-TRANSCRIPT-v1";
/// KMAC256 customization label for per-stream directional key derivation.
const STREAM_KEY_KMAC_CUSTOM: &[u8] = b"ZTK-ASSIST-STREAM-KEY-v1";
/// Direction tag byte for `Edge -> Support` frames.
const DIR_EDGE_TO_SUPPORT: u8 = 0x01;
/// Direction tag byte for `Support -> Edge` frames.
const DIR_SUPPORT_TO_EDGE: u8 = 0x02;
/// RFC 8410 DER PKCS#8 v1 prefix for a 32-byte Ed25519 private key seed.
const ED25519_PKCS8_PREFIX: [u8; 16] = [
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];

/// Peer role inside a `zetik-assist` post-quantum E2E tunnel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssistRole {
    /// Local factory `zetik-edge` daemon hosting diagnostic RPCs.
    Edge,
    /// Remote support engineer workstation initiating diagnostic RPCs.
    Support,
}

/// First handshake message sent by `zetik-edge` over the Yamux control stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgeHello {
    protocol_version: u8,
    session_code: String,
    edge_nonce: [u8; NONCE_LEN],
    edge_kem_pk: HybridEncapsulationKey,
    edge_verifying_key: CompositeVerifyingKey,
    edge_signature: CompositeSignature,
}

impl EdgeHello {
    /// Returns the rendezvous code bound into this handshake message.
    #[must_use]
    pub fn session_code(&self) -> &str {
        &self.session_code
    }

    /// Returns the edge node's composite verifying key.
    #[must_use]
    pub const fn edge_verifying_key(&self) -> &CompositeVerifyingKey {
        &self.edge_verifying_key
    }

    /// Serializes this `EdgeHello` into a length-prefixed binary wire message.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.unsigned_body_bytes();
        write_len_prefixed(&mut out, &self.edge_signature.to_bytes());
        out
    }

    /// Parses a binary `EdgeHello` wire message.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::InvalidCiphertext`] or key/signature parse errors on malformed input.
    pub fn from_bytes(bytes: impl AsRef<[u8]>) -> Result<Self, CryptoError> {
        let mut cursor = bytes.as_ref();
        let version = read_u8(&mut cursor)?;
        if version != ASSIST_PROTOCOL_VERSION {
            return Err(CryptoError::InvalidCiphertext);
        }
        let code_bytes = read_len_prefixed(&mut cursor)?;
        let session_code =
            String::from_utf8(code_bytes.to_vec()).map_err(|_| CryptoError::InvalidCiphertext)?;
        let edge_nonce = read_array::<NONCE_LEN>(&mut cursor)?;
        let kem_pk_bytes = read_len_prefixed(&mut cursor)?;
        let edge_kem_pk = HybridEncapsulationKey::from_bytes(kem_pk_bytes)?;
        let vk_bytes = read_len_prefixed(&mut cursor)?;
        let edge_verifying_key = CompositeVerifyingKey::from_bytes(vk_bytes)?;
        let sig_bytes = read_len_prefixed(&mut cursor)?;
        let edge_signature = CompositeSignature::from_bytes(sig_bytes)?;

        if !cursor.is_empty() {
            return Err(CryptoError::InvalidCiphertext);
        }

        Ok(Self {
            protocol_version: version,
            session_code,
            edge_nonce,
            edge_kem_pk,
            edge_verifying_key,
            edge_signature,
        })
    }

    fn unsigned_body_bytes(&self) -> Vec<u8> {
        encode_edge_hello_unsigned(
            self.protocol_version,
            &self.session_code,
            &self.edge_nonce,
            &self.edge_kem_pk,
            &self.edge_verifying_key,
        )
    }
}

fn encode_edge_hello_unsigned(
    protocol_version: u8,
    session_code: &str,
    edge_nonce: &[u8; NONCE_LEN],
    edge_kem_pk: &HybridEncapsulationKey,
    edge_verifying_key: &CompositeVerifyingKey,
) -> Vec<u8> {
    let mut out = Vec::new();
    out.push(protocol_version);
    write_len_prefixed(&mut out, session_code.as_bytes());
    out.extend_from_slice(edge_nonce);
    write_len_prefixed(&mut out, &edge_kem_pk.to_bytes());
    write_len_prefixed(&mut out, &edge_verifying_key.to_bytes());
    out
}

/// Second handshake message sent by the remote support engineer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupportAuth {
    support_nonce: [u8; NONCE_LEN],
    kem_envelope: HybridEnvelope,
    support_verifying_key: CompositeVerifyingKey,
    support_signature: CompositeSignature,
}

impl SupportAuth {
    /// Returns the support engineer's composite verifying key.
    #[must_use]
    pub const fn support_verifying_key(&self) -> &CompositeVerifyingKey {
        &self.support_verifying_key
    }

    /// Serializes this `SupportAuth` into a length-prefixed binary wire message.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.unsigned_body_bytes();
        write_len_prefixed(&mut out, &self.support_signature.to_bytes());
        out
    }

    /// Parses a binary `SupportAuth` wire message.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::InvalidCiphertext`] or key/signature parse errors on malformed input.
    pub fn from_bytes(bytes: impl AsRef<[u8]>) -> Result<Self, CryptoError> {
        let mut cursor = bytes.as_ref();
        let support_nonce = read_array::<NONCE_LEN>(&mut cursor)?;
        let env_bytes = read_len_prefixed(&mut cursor)?;
        let kem_envelope = HybridEnvelope::from_bytes(env_bytes)?;
        let vk_bytes = read_len_prefixed(&mut cursor)?;
        let support_verifying_key = CompositeVerifyingKey::from_bytes(vk_bytes)?;
        let sig_bytes = read_len_prefixed(&mut cursor)?;
        let support_signature = CompositeSignature::from_bytes(sig_bytes)?;

        if !cursor.is_empty() {
            return Err(CryptoError::InvalidCiphertext);
        }

        Ok(Self {
            support_nonce,
            kem_envelope,
            support_verifying_key,
            support_signature,
        })
    }

    fn unsigned_body_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&self.support_nonce);
        write_len_prefixed(&mut out, &self.kem_envelope.to_bytes());
        write_len_prefixed(&mut out, &self.support_verifying_key.to_bytes());
        out
    }
}

/// In-flight edge-side state for the `zetik-assist` mutual PQC handshake.
pub struct AssistEdgeHandshake {
    edge_hello_bytes: Vec<u8>,
    edge_kem_sk: HybridDecapsulationKey,
    authorized_support_keys: Vec<CompositeVerifyingKey>,
}

impl Debug for AssistEdgeHandshake {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AssistEdgeHandshake")
            .field(
                "authorized_support_keys",
                &self.authorized_support_keys.len(),
            )
            .finish_non_exhaustive()
    }
}

impl AssistEdgeHandshake {
    /// Starts an edge-side handshake and produces the signed [`EdgeHello`] message.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError`] if key generation or composite signing fails.
    pub fn initiate(
        session_code: impl Into<String>,
        edge_signing_key: &CompositeSigningKey,
        authorized_support_keys: Vec<CompositeVerifyingKey>,
    ) -> Result<(Self, EdgeHello), CryptoError> {
        let session_code = session_code.into();
        let mut edge_nonce = [0_u8; NONCE_LEN];
        getrandom::fill(&mut edge_nonce).map_err(|_| CryptoError::RngFailure)?;

        let edge_kem_secret = HybridDecapsulationKey::generate(SuiteId::X25519MlKem768Aes256Gcm)?;
        let edge_kem_public = edge_kem_secret.encapsulation_key();
        let edge_verifying_key = edge_signing_key.verifying_key();

        let unsigned = encode_edge_hello_unsigned(
            ASSIST_PROTOCOL_VERSION,
            &session_code,
            &edge_nonce,
            &edge_kem_public,
            &edge_verifying_key,
        );

        let edge_signature = edge_signing_key.sign(Domain::AssistHandshake, &unsigned)?;

        let hello = EdgeHello {
            protocol_version: ASSIST_PROTOCOL_VERSION,
            session_code,
            edge_nonce,
            edge_kem_pk: edge_kem_public,
            edge_verifying_key,
            edge_signature,
        };
        let edge_hello_bytes = hello.to_bytes();

        Ok((
            Self {
                edge_hello_bytes,
                edge_kem_sk: edge_kem_secret,
                authorized_support_keys,
            },
            hello,
        ))
    }

    /// Verifies [`SupportAuth`], decapsulates the hybrid secret, and derives [`AssistSessionKeys`].
    ///
    /// Consumes `self` so the ephemeral [`HybridDecapsulationKey`] is dropped and zeroized
    /// immediately upon handshake completion.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::UnauthorizedPeer`] if the support key is not authorized,
    /// [`CryptoError::VerificationFailed`] on bad composite signature, or
    /// [`CryptoError::DecryptionFailed`] if KEM decapsulation fails.
    pub fn complete(self, support_auth: &SupportAuth) -> Result<AssistSessionKeys, CryptoError> {
        let is_authorized = self
            .authorized_support_keys
            .iter()
            .any(|allowed| allowed == &support_auth.support_verifying_key);
        if !is_authorized {
            return Err(CryptoError::UnauthorizedPeer);
        }

        let transcript = build_support_transcript(&self.edge_hello_bytes, support_auth);
        support_auth.support_verifying_key.verify(
            Domain::AssistHandshake,
            &transcript,
            &support_auth.support_signature,
        )?;

        let kem_aad = build_kem_aad(&self.edge_hello_bytes, &support_auth.support_nonce);
        let secret_vec = Zeroizing::new(self.edge_kem_sk.open(
            Domain::AssistHandshake,
            &kem_aad,
            &support_auth.kem_envelope,
        )?);
        if secret_vec.len() != MASTER_SECRET_LEN {
            return Err(CryptoError::DecryptionFailed);
        }

        let mut master_secret = Zeroizing::new([0_u8; MASTER_SECRET_LEN]);
        master_secret.copy_from_slice(&secret_vec);

        let full_transcript =
            build_full_transcript(&self.edge_hello_bytes, &support_auth.to_bytes());
        Ok(AssistSessionKeys::derive(&master_secret, &full_transcript))
    }
}

/// Stateless support-side responder for the `zetik-assist` mutual PQC handshake.
#[derive(Debug, Clone, Copy)]
pub struct AssistSupportHandshake;

impl AssistSupportHandshake {
    /// Verifies [`EdgeHello`], seals a fresh hybrid secret, and signs [`SupportAuth`].
    ///
    /// If `expected_edge_key` is `Some`, rejects any `EdgeHello` signed by a different key.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::UnauthorizedPeer`] if the edge key does not match the pin,
    /// [`CryptoError::VerificationFailed`] on invalid signature or mismatched session code,
    /// or [`CryptoError::RngFailure`] on CSPRNG failure.
    pub fn respond(
        expected_session_code: &str,
        edge_hello: &EdgeHello,
        support_signing_key: &CompositeSigningKey,
        expected_edge_key: Option<&CompositeVerifyingKey>,
    ) -> Result<(AssistSessionKeys, SupportAuth), CryptoError> {
        if edge_hello.session_code != expected_session_code {
            return Err(CryptoError::VerificationFailed);
        }
        if let Some(pinned) = expected_edge_key
            && &edge_hello.edge_verifying_key != pinned
        {
            return Err(CryptoError::UnauthorizedPeer);
        }

        let unsigned_hello = edge_hello.unsigned_body_bytes();
        edge_hello.edge_verifying_key.verify(
            Domain::AssistHandshake,
            &unsigned_hello,
            &edge_hello.edge_signature,
        )?;

        let edge_hello_bytes = edge_hello.to_bytes();
        let mut support_nonce = [0_u8; NONCE_LEN];
        let mut master_secret = Zeroizing::new([0_u8; MASTER_SECRET_LEN]);
        getrandom::fill(&mut support_nonce).map_err(|_| CryptoError::RngFailure)?;
        getrandom::fill(&mut *master_secret).map_err(|_| CryptoError::RngFailure)?;

        let kem_aad = build_kem_aad(&edge_hello_bytes, &support_nonce);
        let kem_envelope =
            edge_hello
                .edge_kem_pk
                .seal(Domain::AssistHandshake, &kem_aad, *master_secret)?;
        let support_verifying_key = support_signing_key.verifying_key();

        let mut unsigned_auth = Vec::new();
        unsigned_auth.extend_from_slice(&support_nonce);
        write_len_prefixed(&mut unsigned_auth, &kem_envelope.to_bytes());
        write_len_prefixed(&mut unsigned_auth, &support_verifying_key.to_bytes());

        let mut transcript = Vec::with_capacity(edge_hello_bytes.len() + unsigned_auth.len());
        transcript.extend_from_slice(&edge_hello_bytes);
        transcript.extend_from_slice(&unsigned_auth);

        let support_signature = support_signing_key.sign(Domain::AssistHandshake, &transcript)?;
        let auth = SupportAuth {
            support_nonce,
            kem_envelope,
            support_verifying_key,
            support_signature,
        };

        let full_transcript = build_full_transcript(&edge_hello_bytes, &auth.to_bytes());
        let keys = AssistSessionKeys::derive(&master_secret, &full_transcript);
        Ok((keys, auth))
    }
}

/// Master E2E session secret derived from the post-quantum handshake.
///
/// Key material is zeroized on drop and can be explicitly wiped via [`Self::zeroize_state`].
pub struct AssistSessionKeys {
    master_key: Zeroizing<[u8; MASTER_SECRET_LEN]>,
    session_id: [u8; 32],
    destroyed: bool,
}

impl Debug for AssistSessionKeys {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AssistSessionKeys")
            .field("destroyed", &self.destroyed)
            .finish_non_exhaustive()
    }
}

impl Drop for AssistSessionKeys {
    fn drop(&mut self) {
        self.zeroize_state();
    }
}

impl AssistSessionKeys {
    fn derive(master_secret: &[u8; MASTER_SECRET_LEN], full_transcript: &[u8]) -> Self {
        let mut kmac = Kmac::v256(master_secret, TRANSCRIPT_KMAC_CUSTOM);
        kmac.update(full_transcript);
        let mut out = Zeroizing::new([0_u8; 64]);
        kmac.finalize(&mut *out);

        let mut master_key = Zeroizing::new([0_u8; MASTER_SECRET_LEN]);
        master_key.copy_from_slice(&out[..32]);
        let mut session_id = [0_u8; 32];
        session_id.copy_from_slice(&out[32..64]);

        Self {
            master_key,
            session_id,
            destroyed: false,
        }
    }

    /// Returns the 32-byte transcript-bound session identifier.
    #[must_use]
    pub const fn session_id(&self) -> &[u8; 32] {
        &self.session_id
    }

    /// Immediately zeroizes master key material in RAM and marks the session destroyed.
    pub fn zeroize_state(&mut self) {
        self.master_key.zeroize();
        self.session_id.zeroize();
        self.destroyed = true;
    }

    /// Derives an independent directional [`AssistCipherState`] for Yamux stream `stream_id`.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::SessionDestroyed`] if keys have already been zeroized.
    pub fn derive_stream_cipher(
        &self,
        stream_id: u32,
        role: AssistRole,
    ) -> Result<AssistCipherState, CryptoError> {
        if self.destroyed {
            return Err(CryptoError::SessionDestroyed);
        }

        let (e2s_key, e2s_salt) = derive_direction_material(
            &self.master_key,
            &self.session_id,
            stream_id,
            DIR_EDGE_TO_SUPPORT,
        );
        let (s2e_key, s2e_salt) = derive_direction_material(
            &self.master_key,
            &self.session_id,
            stream_id,
            DIR_SUPPORT_TO_EDGE,
        );

        let (send_key, send_salt, send_dir, recv_key, recv_salt, recv_dir) = match role {
            AssistRole::Edge => (
                e2s_key,
                e2s_salt,
                DIR_EDGE_TO_SUPPORT,
                s2e_key,
                s2e_salt,
                DIR_SUPPORT_TO_EDGE,
            ),
            AssistRole::Support => (
                s2e_key,
                s2e_salt,
                DIR_SUPPORT_TO_EDGE,
                e2s_key,
                e2s_salt,
                DIR_EDGE_TO_SUPPORT,
            ),
        };

        Ok(AssistCipherState {
            session_id: self.session_id,
            stream_id,
            send_key,
            send_salt: Zeroizing::new(send_salt),
            send_dir,
            send_seq: 0,
            recv_key,
            recv_salt: Zeroizing::new(recv_salt),
            recv_dir,
            recv_seq: 0,
            destroyed: false,
        })
    }
}

/// Bidirectional `AES-256-GCM` stream cipher with strict monotonic replay protection.
///
/// Key material is zeroized on drop and can be explicitly wiped via [`Self::zeroize_state`].
pub struct AssistCipherState {
    session_id: [u8; 32],
    stream_id: u32,
    send_key: SymmetricKey,
    send_salt: Zeroizing<[u8; STREAM_SALT_LEN]>,
    send_dir: u8,
    send_seq: u64,
    recv_key: SymmetricKey,
    recv_salt: Zeroizing<[u8; STREAM_SALT_LEN]>,
    recv_dir: u8,
    recv_seq: u64,
    destroyed: bool,
}

impl Debug for AssistCipherState {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AssistCipherState")
            .field("stream_id", &self.stream_id)
            .field("send_seq", &self.send_seq)
            .field("recv_seq", &self.recv_seq)
            .field("destroyed", &self.destroyed)
            .finish_non_exhaustive()
    }
}

impl Drop for AssistCipherState {
    fn drop(&mut self) {
        self.zeroize_state();
    }
}

impl AssistCipherState {
    /// Immediately wipes directional keys and salts in RAM and disables this cipher.
    pub fn zeroize_state(&mut self) {
        self.send_key = SymmetricKey::from_bytes([0_u8; 32]);
        self.recv_key = SymmetricKey::from_bytes([0_u8; 32]);
        self.send_salt.zeroize();
        self.recv_salt.zeroize();
        self.session_id.zeroize();
        self.destroyed = true;
    }

    /// Encrypts `plaintext` into a sequence-numbered authenticated frame.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::SessionDestroyed`] if zeroized or [`CryptoError::DecryptionFailed`]
    /// if the 64-bit sequence space is exhausted or encryption fails.
    pub fn seal_frame(&mut self, plaintext: impl AsRef<[u8]>) -> Result<Vec<u8>, CryptoError> {
        if self.destroyed {
            return Err(CryptoError::SessionDestroyed);
        }
        let seq = self.send_seq;
        let next_seq = seq.checked_add(1).ok_or(CryptoError::DecryptionFailed)?;

        let nonce = build_stream_nonce(*self.send_salt, seq);
        let aad = build_stream_aad(&self.session_id, self.stream_id, self.send_dir, seq);
        let ciphertext = encrypt_aead(&self.send_key, &nonce, aad, plaintext)?;

        self.send_seq = next_seq;
        let mut frame = Vec::with_capacity(FRAME_SEQ_LEN + ciphertext.len());
        frame.extend_from_slice(&seq.to_be_bytes());
        frame.extend_from_slice(&ciphertext);
        Ok(frame)
    }

    /// Authenticates and decrypts a sequence-numbered frame, rejecting replays and tampering.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::SessionDestroyed`] if zeroized,
    /// [`CryptoError::ReplayDetected`] if the sequence number does not match the expected counter,
    /// or [`CryptoError::DecryptionFailed`] if authentication fails.
    pub fn open_frame(&mut self, frame: impl AsRef<[u8]>) -> Result<Vec<u8>, CryptoError> {
        if self.destroyed {
            return Err(CryptoError::SessionDestroyed);
        }
        let data = frame.as_ref();
        if data.len() < FRAME_SEQ_LEN + 16 {
            return Err(CryptoError::DecryptionFailed);
        }

        let mut seq_bytes = [0_u8; FRAME_SEQ_LEN];
        seq_bytes.copy_from_slice(&data[..FRAME_SEQ_LEN]);
        let seq = u64::from_be_bytes(seq_bytes);

        if seq != self.recv_seq {
            return Err(CryptoError::ReplayDetected {
                expected: self.recv_seq,
                actual: seq,
            });
        }

        let nonce = build_stream_nonce(*self.recv_salt, seq);
        let aad = build_stream_aad(&self.session_id, self.stream_id, self.recv_dir, seq);
        let plaintext = decrypt_aead(&self.recv_key, &nonce, aad, &data[FRAME_SEQ_LEN..])?;

        self.recv_seq = seq.checked_add(1).ok_or(CryptoError::DecryptionFailed)?;
        Ok(plaintext)
    }
}

/// Zeroizing RFC 8410 PKCS#8 DER-encoded private key material.
///
/// Key bytes are wiped from RAM on drop and redacted in [`Debug`] output.
pub struct Pkcs8DerKey(Zeroizing<Vec<u8>>);

impl Debug for Pkcs8DerKey {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        f.write_str("Pkcs8DerKey([REDACTED])")
    }
}

impl Pkcs8DerKey {
    /// Returns the raw PKCS#8 DER-encoded private key bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

/// Pure-Rust Ed25519 keypair helper for TLS 1.3 certificates without raw crypto deps.
///
/// Secret key material is zeroized on drop and redacted in [`Debug`] output.
pub struct Ed25519TlsKey {
    seed: Zeroizing<[u8; 32]>,
}

impl Debug for Ed25519TlsKey {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        f.write_str("Ed25519TlsKey([REDACTED])")
    }
}

impl Ed25519TlsKey {
    /// Generates a fresh Ed25519 keypair for TLS 1.3 server certificates.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::RngFailure`] if the system CSPRNG fails.
    pub fn generate() -> Result<Self, CryptoError> {
        let mut seed = Zeroizing::new([0_u8; 32]);
        getrandom::fill(&mut *seed).map_err(|_| CryptoError::RngFailure)?;
        Ok(Self { seed })
    }

    /// Reconstructs an Ed25519 TLS keypair from a 32-byte private seed.
    #[must_use]
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self {
            seed: Zeroizing::new(seed),
        }
    }

    /// Reconstructs an Ed25519 TLS keypair from RFC 8410 PKCS#8 v1 DER bytes.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::KeyParsingFailed`] if the DER length or prefix is invalid.
    pub fn from_pkcs8_der(der: impl AsRef<[u8]>) -> Result<Self, CryptoError> {
        let bytes = der.as_ref();
        if bytes.len() != ED25519_PKCS8_PREFIX.len() + 32 {
            return Err(CryptoError::KeyParsingFailed);
        }
        if !constant_time_eq_bytes(&bytes[..ED25519_PKCS8_PREFIX.len()], &ED25519_PKCS8_PREFIX) {
            return Err(CryptoError::KeyParsingFailed);
        }
        let mut seed = [0_u8; 32];
        seed.copy_from_slice(&bytes[ED25519_PKCS8_PREFIX.len()..]);
        Ok(Self::from_seed(seed))
    }

    /// Returns the 32-byte Ed25519 public verifying key.
    #[must_use]
    pub fn public_key_bytes(&self) -> [u8; 32] {
        let sk = Ed25519SigningKey::from_bytes(&self.seed);
        sk.verifying_key().to_bytes()
    }

    /// Exports the private key in RFC 8410 PKCS#8 v1 DER format.
    #[must_use]
    pub fn to_pkcs8_der(&self) -> Pkcs8DerKey {
        let mut der = Zeroizing::new(Vec::with_capacity(ED25519_PKCS8_PREFIX.len() + 32));
        der.extend_from_slice(&ED25519_PKCS8_PREFIX);
        der.extend_from_slice(&*self.seed);
        Pkcs8DerKey(der)
    }

    /// Signs `message` with raw Ed25519 (RFC 8032) for X.509 certificate issuance.
    #[must_use]
    pub fn sign_raw(&self, message: &[u8]) -> [u8; 64] {
        let sk = Ed25519SigningKey::from_bytes(&self.seed);
        sk.sign(message).to_bytes()
    }
}

/// Compares two opaque byte tokens in constant time.
#[must_use]
pub fn constant_time_eq_bytes(lhs: &[u8], rhs: &[u8]) -> bool {
    bool::from(lhs.ct_eq(rhs))
}

fn derive_direction_material(
    master_key: &[u8; MASTER_SECRET_LEN],
    session_id: &[u8; 32],
    stream_id: u32,
    direction: u8,
) -> (SymmetricKey, [u8; STREAM_SALT_LEN]) {
    let mut kmac = Kmac::v256(master_key, STREAM_KEY_KMAC_CUSTOM);
    kmac.update(session_id);
    kmac.update(&stream_id.to_be_bytes());
    kmac.update(&[direction]);
    let mut derived = Zeroizing::new([0_u8; 32 + STREAM_SALT_LEN]);
    kmac.finalize(&mut *derived);

    let mut key_bytes = [0_u8; 32];
    key_bytes.copy_from_slice(&derived[..32]);
    let mut salt = [0_u8; STREAM_SALT_LEN];
    salt.copy_from_slice(&derived[32..36]);
    (SymmetricKey::from_bytes(key_bytes), salt)
}

fn build_stream_nonce(salt: [u8; STREAM_SALT_LEN], seq: u64) -> [u8; 12] {
    let mut nonce = [0_u8; 12];
    nonce[..STREAM_SALT_LEN].copy_from_slice(&salt);
    nonce[STREAM_SALT_LEN..].copy_from_slice(&seq.to_be_bytes());
    nonce
}

fn build_stream_aad(session_id: &[u8; 32], stream_id: u32, direction: u8, seq: u64) -> Vec<u8> {
    let mut payload = Vec::with_capacity(32 + 4 + 1 + 8);
    payload.extend_from_slice(session_id);
    payload.extend_from_slice(&stream_id.to_be_bytes());
    payload.push(direction);
    payload.extend_from_slice(&seq.to_be_bytes());
    frame_domain_message(
        SuiteId::X25519MlKem768Aes256Gcm,
        Domain::AssistStream,
        payload,
    )
}

fn build_kem_aad(edge_hello_bytes: &[u8], support_nonce: &[u8; NONCE_LEN]) -> Vec<u8> {
    let mut out = Vec::with_capacity(edge_hello_bytes.len() + NONCE_LEN);
    out.extend_from_slice(edge_hello_bytes);
    out.extend_from_slice(support_nonce);
    out
}

fn build_support_transcript(edge_hello_bytes: &[u8], support_auth: &SupportAuth) -> Vec<u8> {
    let unsigned_auth = support_auth.unsigned_body_bytes();
    let mut out = Vec::with_capacity(edge_hello_bytes.len() + unsigned_auth.len());
    out.extend_from_slice(edge_hello_bytes);
    out.extend_from_slice(&unsigned_auth);
    out
}

fn build_full_transcript(edge_hello_bytes: &[u8], support_auth_bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(edge_hello_bytes.len() + support_auth_bytes.len());
    out.extend_from_slice(edge_hello_bytes);
    out.extend_from_slice(support_auth_bytes);
    out
}

fn write_len_prefixed(out: &mut Vec<u8>, bytes: &[u8]) {
    let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(bytes);
}

fn read_u8(cursor: &mut &[u8]) -> Result<u8, CryptoError> {
    let Some((&first, rest)) = cursor.split_first() else {
        return Err(CryptoError::InvalidCiphertext);
    };
    *cursor = rest;
    Ok(first)
}

fn read_array<const N: usize>(cursor: &mut &[u8]) -> Result<[u8; N], CryptoError> {
    if cursor.len() < N {
        return Err(CryptoError::InvalidCiphertext);
    }
    let (head, rest) = cursor.split_at(N);
    *cursor = rest;
    let mut arr = [0_u8; N];
    arr.copy_from_slice(head);
    Ok(arr)
}

fn read_len_prefixed<'a>(cursor: &mut &'a [u8]) -> Result<&'a [u8], CryptoError> {
    let len_bytes = read_array::<4>(cursor)?;
    let len = usize::try_from(u32::from_be_bytes(len_bytes))
        .map_err(|_| CryptoError::InvalidCiphertext)?;
    if cursor.len() < len {
        return Err(CryptoError::InvalidCiphertext);
    }
    let (head, rest) = cursor.split_at(len);
    *cursor = rest;
    Ok(head)
}
