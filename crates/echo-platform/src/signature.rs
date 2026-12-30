//! RS256 / ES256 signature checks with Windows CNG (ID tokens). Public keys only.

use windows::Win32::Security::Cryptography::{
    BCryptDestroyKey, BCryptImportKeyPair, BCryptVerifySignature, BCRYPT_ALG_HANDLE, BCRYPT_ECCPUBLIC_BLOB,
    BCRYPT_ECDSA_P256_ALG_HANDLE, BCRYPT_ECDSA_PUBLIC_P256_MAGIC, BCRYPT_FLAGS, BCRYPT_KEY_HANDLE, BCRYPT_PAD_PKCS1,
    BCRYPT_PKCS1_PADDING_INFO, BCRYPT_RSAPUBLIC_BLOB, BCRYPT_RSAPUBLIC_MAGIC, BCRYPT_RSA_ALG_HANDLE,
    BCRYPT_SHA256_ALGORITHM,
};

/// Smallest and largest RSA modulus accepted, in bytes (2048 to 8192 bits).
const RSA_BYTES: std::ops::RangeInclusive<usize> = 256..=1024;

struct Key(BCRYPT_KEY_HANDLE);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful import or generation and is destroyed once.
        unsafe {
            let _ = BCryptDestroyKey(self.0);
        }
    }
}

fn import(alg: BCRYPT_ALG_HANDLE, kind: windows::core::PCWSTR, blob: &[u8]) -> Option<Key> {
    let mut key = BCRYPT_KEY_HANDLE::default();
    // SAFETY: `alg` is a CNG pseudo handle; `blob` carries its length and `key` is a valid out pointer.
    unsafe { BCryptImportKeyPair(alg, None, kind, &mut key, blob, 0) }.ok().ok()?;
    Some(Key(key))
}

fn trimmed(mut bytes: &[u8]) -> &[u8] {
    while let [0, rest @ ..] = bytes {
        bytes = rest;
    }
    bytes
}

/// PKCS#1 v1.5 with SHA-256. `n` and `e` are big-endian. Any malformed input is `false`.
pub fn verify_rs256(n: &[u8], e: &[u8], digest: &[u8; 32], signature: &[u8]) -> bool {
    let (n, e) = (trimmed(n), trimmed(e));
    if !RSA_BYTES.contains(&n.len()) || e.is_empty() || e.len() > 8 || e == [1] {
        return false;
    }
    let header = [BCRYPT_RSAPUBLIC_MAGIC.0, (n.len() * 8) as u32, e.len() as u32, n.len() as u32, 0, 0];
    let mut blob: Vec<u8> = header.iter().flat_map(|v| v.to_le_bytes()).collect();
    blob.extend_from_slice(e);
    blob.extend_from_slice(n);
    let Some(key) = import(BCRYPT_RSA_ALG_HANDLE, BCRYPT_RSAPUBLIC_BLOB, &blob) else {
        return false;
    };
    let padding = BCRYPT_PKCS1_PADDING_INFO { pszAlgId: BCRYPT_SHA256_ALGORITHM };
    // SAFETY: the padding struct outlives the call and matches BCRYPT_PAD_PKCS1; the slices carry their lengths.
    unsafe {
        BCryptVerifySignature(key.0, Some(std::ptr::from_ref(&padding).cast()), digest, signature, BCRYPT_PAD_PKCS1)
    }
    .is_ok()
}

/// ECDSA P-256 over a SHA-256 digest; `signature` is `r || s` as in JWS.
pub fn verify_es256(x: &[u8], y: &[u8], digest: &[u8; 32], signature: &[u8]) -> bool {
    if x.is_empty() || x.len() > 32 || y.is_empty() || y.len() > 32 || signature.len() != 64 {
        return false;
    }
    let mut blob: Vec<u8> = [BCRYPT_ECDSA_PUBLIC_P256_MAGIC, 32].iter().flat_map(|v| v.to_le_bytes()).collect();
    for part in [x, y] {
        blob.resize(blob.len() + 32 - part.len(), 0);
        blob.extend_from_slice(part);
    }
    // The import rejects points that are not on the curve.
    let Some(key) = import(BCRYPT_ECDSA_P256_ALG_HANDLE, BCRYPT_ECCPUBLIC_BLOB, &blob) else {
        return false;
    };
    // SAFETY: no padding info for ECDSA; the slices carry their lengths.
    unsafe { BCryptVerifySignature(key.0, None, digest, signature, BCRYPT_FLAGS(0)) }.is_ok()
}

/// Throwaway key pairs so tests can sign fake ID tokens.
#[cfg(any(test, feature = "test-signer"))]
pub mod test_signer {
    use super::*;
    use windows::Win32::Security::Cryptography::{
        BCryptExportKey, BCryptFinalizeKeyPair, BCryptGenerateKeyPair, BCryptSignHash,
    };

    fn generate(alg: BCRYPT_ALG_HANDLE, bits: u32, kind: windows::core::PCWSTR) -> (Key, Vec<u8>) {
        let mut handle = BCRYPT_KEY_HANDLE::default();
        // SAFETY: pseudo handle and a valid out pointer.
        unsafe { BCryptGenerateKeyPair(alg, &mut handle, bits, 0) }.ok().expect("generate key");
        let key = Key(handle);
        let mut blob = vec![0u8; 2048];
        let mut used = 0;
        // SAFETY: the handle is live; `blob` carries its length and `used` is a valid out pointer.
        unsafe {
            BCryptFinalizeKeyPair(key.0, 0).ok().expect("finalize key");
            BCryptExportKey(key.0, None, kind, Some(&mut blob), &mut used, 0).ok().expect("export key");
        }
        blob.truncate(used as usize);
        (key, blob)
    }

    // SAFETY: CNG key handles may be used from any thread; signing does not change the key.
    unsafe impl Send for Key {}
    // SAFETY: as above.
    unsafe impl Sync for Key {}

    pub struct RsaSigner {
        key: Key,
        pub n: Vec<u8>,
        pub e: Vec<u8>,
    }

    impl RsaSigner {
        #[allow(clippy::new_without_default)]
        pub fn new() -> Self {
            let (key, blob) = generate(BCRYPT_RSA_ALG_HANDLE, 2048, BCRYPT_RSAPUBLIC_BLOB);
            let e_len = u32::from_le_bytes([blob[8], blob[9], blob[10], blob[11]]) as usize;
            let e = blob[24..24 + e_len].to_vec();
            let n = blob[24 + e_len..].to_vec();
            Self { key, n, e }
        }

        pub fn sign(&self, digest: &[u8; 32]) -> Vec<u8> {
            let padding = BCRYPT_PKCS1_PADDING_INFO { pszAlgId: BCRYPT_SHA256_ALGORITHM };
            let mut out = vec![0u8; self.n.len()];
            let mut used = 0;
            // SAFETY: padding and buffers outlive the call.
            unsafe {
                BCryptSignHash(
                    self.key.0,
                    Some(std::ptr::from_ref(&padding).cast()),
                    digest,
                    Some(&mut out),
                    &mut used,
                    BCRYPT_PAD_PKCS1,
                )
            }
            .ok()
            .expect("sign");
            out.truncate(used as usize);
            out
        }
    }

    pub struct EcSigner {
        key: Key,
        pub x: Vec<u8>,
        pub y: Vec<u8>,
    }

    impl EcSigner {
        #[allow(clippy::new_without_default)]
        pub fn new() -> Self {
            let (key, blob) = generate(BCRYPT_ECDSA_P256_ALG_HANDLE, 256, BCRYPT_ECCPUBLIC_BLOB);
            Self { key, x: blob[8..40].to_vec(), y: blob[40..72].to_vec() }
        }

        pub fn sign(&self, digest: &[u8; 32]) -> Vec<u8> {
            let mut out = vec![0u8; 64];
            let mut used = 0;
            // SAFETY: buffers outlive the call; no padding info for ECDSA.
            unsafe { BCryptSignHash(self.key.0, None, digest, Some(&mut out), &mut used, BCRYPT_FLAGS(0)) }
                .ok()
                .expect("sign");
            out.truncate(used as usize);
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{test_signer::*, *};

    #[test]
    fn rs256_and_es256_roundtrip_and_tamper() {
        let digest = [7u8; 32];
        let mut other = digest;
        other[0] ^= 1;

        let rsa = RsaSigner::new();
        let sig = rsa.sign(&digest);
        assert!(verify_rs256(&rsa.n, &rsa.e, &digest, &sig));
        assert!(!verify_rs256(&rsa.n, &rsa.e, &other, &sig));
        assert!(!verify_rs256(&rsa.n, &[1], &digest, &sig));
        assert!(!verify_rs256(&rsa.n[..128], &rsa.e, &digest, &sig), "short modulus");

        let ec = EcSigner::new();
        let sig = ec.sign(&digest);
        assert!(verify_es256(&ec.x, &ec.y, &digest, &sig));
        assert!(!verify_es256(&ec.x, &ec.y, &other, &sig));
        assert!(!verify_es256(&ec.x, &ec.x, &digest, &sig), "not on the curve");
        assert!(!verify_es256(&ec.x, &ec.y, &digest, &sig[..63]));
    }
}
