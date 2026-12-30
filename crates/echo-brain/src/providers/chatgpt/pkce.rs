use echo_core::update::sha256::hash_bytes;

const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub fn base64url_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity((input.len() * 4).div_ceil(3));
    for chunk in input.chunks(3) {
        let mut block = [0u8; 4];
        block[1..1 + chunk.len()].copy_from_slice(chunk);
        let triple = u32::from_be_bytes(block);
        for i in 0..=chunk.len() {
            out.push(TABLE[((triple >> (18 - 6 * i)) & 0x3f) as usize] as char);
        }
    }
    out
}

pub fn base64url_decode(input: &str) -> Option<Vec<u8>> {
    if input.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    for chunk in input.as_bytes().chunks(4) {
        let mut triple = 0u32;
        for (i, b) in chunk.iter().enumerate() {
            let value = TABLE.iter().position(|t| t == b)? as u32;
            triple |= value << (18 - 6 * i);
        }
        out.extend_from_slice(&triple.to_be_bytes()[1..chunk.len()]);
    }
    Some(out)
}

pub fn random_token() -> Result<String, String> {
    let bytes = echo_platform::bar_metrics::random_bytes::<32>()
        .ok_or_else(|| "system random generator unavailable".to_string())?;
    Ok(base64url_encode(&bytes))
}

pub fn new_uuid_urn() -> Result<String, String> {
    let mut b = echo_platform::bar_metrics::random_bytes::<16>()
        .ok_or_else(|| "system random generator unavailable".to_string())?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!("urn:uuid:{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]))
}

pub fn pkce_challenge(verifier: &str) -> String {
    base64url_encode(&hash_bytes(verifier.as_bytes()))
}

pub fn new_pkce() -> Result<(String, String), String> {
    let verifier = random_token()?;
    let challenge = pkce_challenge(&verifier);
    Ok((verifier, challenge))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc7636_s256_vector() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let want = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert_eq!(pkce_challenge(verifier), want);

        let (v, c) = new_pkce().unwrap();
        assert!(!v.contains('='));
        assert!(!c.contains('='));
        assert_eq!(pkce_challenge(&v), c);
        assert_ne!(new_pkce().unwrap().0, v);
    }

    #[test]
    fn base64url_roundtrip_every_tail() {
        for len in 0..10u8 {
            let data: Vec<u8> = (0..len).map(|i| i.wrapping_mul(97).wrapping_add(250)).collect();
            assert_eq!(base64url_decode(&base64url_encode(&data)), Some(data));
        }
        assert_eq!(base64url_encode(b"fo"), "Zm8");
        assert_eq!(base64url_decode("a"), None);
        assert_eq!(base64url_decode("ab+/"), None);
    }
}
