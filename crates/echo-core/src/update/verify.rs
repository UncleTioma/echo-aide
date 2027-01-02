//! Manifest signature format, base64 decoding, and ECDSA P-256 verification rule.

use super::key::UPDATE_PUBLIC_KEY;
use super::semver::SemVer;
use super::sha256::hash_bytes;
use super::types::{is_valid_sha256_hex, SignatureVerifier, UpdateError, UpdateManifest};

/// Canonical UTF-8 payload signed in GitHub Actions and verified by Echo.
pub fn signed_message(version: &str, sha256_lower: &str, size_bytes: u64) -> String {
    format!("echo-aide update v1\n{version}\n{sha256_lower}\n{size_bytes}\n")
}

/// Decodes standard RFC 4648 base64 (`+`, `/`, `=` padding), rejecting whitespace or non-canonical tails.
pub fn decode_base64(input: &str) -> Option<Vec<u8>> {
    if input.is_empty() || input.len() % 4 != 0 {
        return None;
    }
    let bytes = input.as_bytes();
    let pad = if bytes.ends_with(b"==") {
        2
    } else if bytes.ends_with(b"=") {
        1
    } else {
        0
    };
    let mut out = Vec::with_capacity((bytes.len() / 4) * 3 - pad);
    let last_chunk = bytes.len() / 4 - 1;
    for (idx, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
        let mut vals = [0u32; 4];
        let limit = if idx == last_chunk { 4 - pad } else { 4 };
        for i in 0..limit {
            vals[i] = decode_sextet(chunk[i])?;
        }
        if idx == last_chunk {
            if chunk[limit..].iter().any(|&b| b != b'=') {
                return None;
            }
            if (pad == 2 && (vals[1] & 0x0f) != 0) || (pad == 1 && (vals[2] & 0x03) != 0) {
                return None;
            }
        }
        let triple = (vals[0] << 18) | (vals[1] << 12) | (vals[2] << 6) | vals[3];
        out.push((triple >> 16) as u8);
        if idx < last_chunk || pad < 2 {
            out.push((triple >> 8) as u8);
        }
        if idx < last_chunk || pad == 0 {
            out.push(triple as u8);
        }
    }
    Some(out)
}

fn decode_sextet(b: u8) -> Option<u32> {
    match b {
        b'A'..=b'Z' => Some(u32::from(b - b'A')),
        b'a'..=b'z' => Some(u32::from(b - b'a') + 26),
        b'0'..=b'9' => Some(u32::from(b - b'0') + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Verifies `manifest`'s ECDSA P-256 signature against `public_key` (`X || Y`, 64 bytes).
pub fn verify_manifest_with_key(
    manifest: &UpdateManifest,
    public_key: &[u8],
    verifier: &dyn SignatureVerifier,
) -> Result<(), UpdateError> {
    let key: &[u8; 64] = public_key
        .try_into()
        .map_err(|_| UpdateError::InvalidSignature("update public key is not configured".into()))?;
    if manifest.version.is_empty()
        || manifest.version != manifest.version.trim()
        || manifest.version.contains(['\n', '\r'])
        || SemVer::parse(&manifest.version).is_err()
    {
        return Err(UpdateError::InvalidManifest(format!("version \"{}\": not a version", manifest.version)));
    }
    let sha = manifest.sha256.trim();
    if !is_valid_sha256_hex(sha) {
        return Err(UpdateError::InvalidManifest(format!("version \"{}\": no SHA-256", manifest.version)));
    }
    if manifest.size_bytes == 0 {
        return Err(UpdateError::InvalidSignature("missing size_bytes".into()));
    }
    let sig_str = manifest.signature.trim();
    if sig_str.is_empty() {
        return Err(UpdateError::InvalidSignature("missing signature".into()));
    }
    let sig_bytes = decode_base64(sig_str).ok_or_else(|| UpdateError::InvalidSignature("malformed base64".into()))?;
    let sig: [u8; 64] =
        sig_bytes.try_into().map_err(|_| UpdateError::InvalidSignature("signature must be 64 bytes".into()))?;
    let message = signed_message(&manifest.version, &sha.to_ascii_lowercase(), manifest.size_bytes);
    let digest = hash_bytes(message.as_bytes());
    if !verifier.verify_p256(key, &digest, &sig) {
        return Err(UpdateError::InvalidSignature("signature mismatch".into()));
    }
    Ok(())
}

pub fn verify_manifest(manifest: &UpdateManifest, verifier: &dyn SignatureVerifier) -> Result<(), UpdateError> {
    verify_manifest_with_key(manifest, UPDATE_PUBLIC_KEY, verifier)
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    pub const TEST_PUBLIC_KEY: [u8; 64] = [0x42; 64];

    pub fn fake_sign(key: &[u8; 64], digest: &[u8; 32]) -> [u8; 64] {
        let mut h1 = Vec::with_capacity(96);
        h1.extend_from_slice(key);
        h1.extend_from_slice(digest);
        let r = hash_bytes(&h1);
        let mut h2 = Vec::with_capacity(96);
        h2.extend_from_slice(digest);
        h2.extend_from_slice(key);
        let s = hash_bytes(&h2);
        let mut sig = [0u8; 64];
        sig[..32].copy_from_slice(&r);
        sig[32..].copy_from_slice(&s);
        sig
    }

    pub fn encode_base64(input: &[u8]) -> String {
        const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
        for chunk in input.chunks(3) {
            let mut block = [0u8; 4];
            block[1..1 + chunk.len()].copy_from_slice(chunk);
            let triple = u32::from_be_bytes(block);
            for i in 0..4 {
                if i <= chunk.len() {
                    out.push(TABLE[((triple >> (18 - 6 * i)) & 0x3f) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    pub fn sign_manifest(manifest: &mut UpdateManifest, key: &[u8; 64]) {
        let message = signed_message(&manifest.version, &manifest.sha256.to_ascii_lowercase(), manifest.size_bytes);
        let digest = hash_bytes(message.as_bytes());
        manifest.signature = encode_base64(&fake_sign(key, &digest));
    }

    pub struct FakeVerifier;

    impl SignatureVerifier for FakeVerifier {
        fn verify_p256(&self, public_key: &[u8; 64], digest: &[u8; 32], signature: &[u8; 64]) -> bool {
            fake_sign(public_key, digest) == *signature
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;

    fn signed_sample() -> UpdateManifest {
        let mut m = UpdateManifest {
            version: "1.2.0".into(),
            url: "https://example.com/echo-aide_v1.2.0.exe".into(),
            sha256: "ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef0123456789".into(),
            size_bytes: 12345,
            ..Default::default()
        };
        sign_manifest(&mut m, &TEST_PUBLIC_KEY);
        m
    }

    #[test]
    fn signed_message_matches_exact_wire_format() {
        let msg = signed_message("0.52.0", &"ab".repeat(32), 987654);
        assert_eq!(msg, format!("echo-aide update v1\n0.52.0\n{}\n987654\n", "ab".repeat(32)));
        assert!(msg.ends_with('\n'));
        assert!(!msg.contains('\r'));
    }

    #[test]
    fn base64_decodes_rfc4648_vectors_and_rejects_malformed() {
        assert_eq!(decode_base64("Zg=="), Some(b"f".to_vec()));
        assert_eq!(decode_base64("Zm8="), Some(b"fo".to_vec()));
        assert_eq!(decode_base64("Zm9v"), Some(b"foo".to_vec()));
        assert_eq!(decode_base64("Zm9vYmFy"), Some(b"foobar".to_vec()));
        for len in 0..=68 {
            let data: Vec<u8> = (0..len).map(|i| (i as u8).wrapping_mul(31)).collect();
            if !data.is_empty() {
                assert_eq!(decode_base64(&encode_base64(&data)), Some(data));
            }
        }
        for bad in ["", "Zg", "Zg=", "Zg===", "Z===", "Zh==", "Zm9=", "ab-_", "Zm 9v", "A==B"] {
            assert_eq!(decode_base64(bad), None, "{bad}");
        }
    }

    #[test]
    fn accepts_good_signature_and_refuses_tampering() {
        let m = signed_sample();
        verify_manifest_with_key(&m, &TEST_PUBLIC_KEY, &FakeVerifier).unwrap();

        // Built-in key is empty until scripts/new_update_key.ps1 runs.
        assert!(matches!(verify_manifest(&m, &FakeVerifier), Err(UpdateError::InvalidSignature(_))));

        // Wrong key.
        assert!(matches!(
            verify_manifest_with_key(&m, &[0x99; 64], &FakeVerifier),
            Err(UpdateError::InvalidSignature(_))
        ));

        // Missing or malformed signature.
        for sig in
            [String::new(), "   ".into(), "not-base64!".into(), encode_base64(&[1u8; 63]), encode_base64(&[1u8; 65])]
        {
            let bad = UpdateManifest { signature: sig.clone(), ..m.clone() };
            assert!(matches!(
                verify_manifest_with_key(&bad, &TEST_PUBLIC_KEY, &FakeVerifier),
                Err(UpdateError::InvalidSignature(_))
            ));
        }

        // Changed version, sha256, or size_bytes.
        let bad_ver = UpdateManifest { version: "1.2.1".into(), ..m.clone() };
        assert!(matches!(
            verify_manifest_with_key(&bad_ver, &TEST_PUBLIC_KEY, &FakeVerifier),
            Err(UpdateError::InvalidSignature(_))
        ));
        let bad_sha = UpdateManifest { sha256: "00".repeat(32), ..m.clone() };
        assert!(matches!(
            verify_manifest_with_key(&bad_sha, &TEST_PUBLIC_KEY, &FakeVerifier),
            Err(UpdateError::InvalidSignature(_))
        ));
        let bad_size = UpdateManifest { size_bytes: m.size_bytes + 1, ..m.clone() };
        assert!(matches!(
            verify_manifest_with_key(&bad_size, &TEST_PUBLIC_KEY, &FakeVerifier),
            Err(UpdateError::InvalidSignature(_))
        ));
        let zero_size = UpdateManifest { size_bytes: 0, ..m };
        assert!(matches!(
            verify_manifest_with_key(&zero_size, &TEST_PUBLIC_KEY, &FakeVerifier),
            Err(UpdateError::InvalidSignature(_))
        ));
    }
}
