//! Unpadded AES-256-CBC (NIST SP 800-38A) used by OPC-UA `Basic256Sha256`.
//!
//! OPC-UA pads and authenticates each chunk itself (HMAC-SHA256 over the
//! ciphertext's plaintext), so these helpers neither pad nor authenticate.

// Rust guideline compliant 2026-12-13

use aes_gcm::aes::Aes256;
use aes_gcm::aes::cipher::{Block, BlockCipherDecrypt as _, BlockCipherEncrypt as _, KeyInit as _};

use crate::error::CryptoError;

/// Length of an AES-256 key in bytes.
pub const AES256_KEY_LEN: usize = 32;

/// Length of one AES block and of the CBC initialization vector, in bytes.
pub const AES_BLOCK_LEN: usize = 16;

/// Encrypts `data` in place with AES-256-CBC, without padding.
///
/// # Errors
///
/// Returns [`CryptoError::InvalidKeyLength`] for a key or IV of the wrong length and
/// [`CryptoError::InvalidCiphertext`] when `data` is not a whole number of blocks.
pub fn aes256_cbc_encrypt(key: &[u8], iv: &[u8], data: &mut [u8]) -> Result<(), CryptoError> {
    let (cipher, mut chain) = prepare(key, iv, data)?;
    for chunk in data.as_chunks_mut::<AES_BLOCK_LEN>().0 {
        for (byte, prev) in chunk.iter_mut().zip(chain.iter()) {
            *byte ^= prev;
        }
        let block = <&mut Block<Aes256>>::try_from(&mut chunk[..])
            .map_err(|_| CryptoError::InvalidCiphertext)?;
        cipher.encrypt_block(block);
        chain = *chunk;
    }
    Ok(())
}

/// Decrypts `data` in place with AES-256-CBC, without removing padding.
///
/// # Errors
///
/// Returns [`CryptoError::InvalidKeyLength`] for a key or IV of the wrong length and
/// [`CryptoError::InvalidCiphertext`] when `data` is not a whole number of blocks.
pub fn aes256_cbc_decrypt(key: &[u8], iv: &[u8], data: &mut [u8]) -> Result<(), CryptoError> {
    let (cipher, mut chain) = prepare(key, iv, data)?;
    for chunk in data.as_chunks_mut::<AES_BLOCK_LEN>().0 {
        let saved = *chunk;
        let block = <&mut Block<Aes256>>::try_from(&mut chunk[..])
            .map_err(|_| CryptoError::InvalidCiphertext)?;
        cipher.decrypt_block(block);
        for (byte, prev) in chunk.iter_mut().zip(chain.iter()) {
            *byte ^= prev;
        }
        chain = saved;
    }
    Ok(())
}

fn prepare(
    key: &[u8],
    iv: &[u8],
    data: &[u8],
) -> Result<(Aes256, [u8; AES_BLOCK_LEN]), CryptoError> {
    if key.len() != AES256_KEY_LEN {
        return Err(CryptoError::InvalidKeyLength {
            expected: AES256_KEY_LEN,
            actual: key.len(),
        });
    }
    let chain: [u8; AES_BLOCK_LEN] = iv.try_into().map_err(|_| CryptoError::InvalidKeyLength {
        expected: AES_BLOCK_LEN,
        actual: iv.len(),
    })?;
    if !data.len().is_multiple_of(AES_BLOCK_LEN) {
        return Err(CryptoError::InvalidCiphertext);
    }
    let cipher = Aes256::new_from_slice(key).map_err(|_| CryptoError::InvalidKeyLength {
        expected: AES256_KEY_LEN,
        actual: key.len(),
    })?;
    Ok((cipher, chain))
}
