//! Detached Ed25519 signatures over the exact bytes of managed configuration documents.
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn decode<const N: usize>(text: &str) -> Result<[u8; N], String> {
    let text = text.trim();
    if text.len() != N * 2 || !text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err(format!("expected {} lowercase hexadecimal characters", N * 2));
    }
    let mut out = [0; N];
    for (dst, pair) in out.iter_mut().zip(text.as_bytes().chunks_exact(2)) {
        let digit = |b: u8| if b <= b'9' { b - b'0' } else { b - b'a' + 10 };
        if let [a, b] = pair {
            *dst = digit(*a) * 16 + digit(*b);
        }
    }
    Ok(out)
}

pub fn verify(document: &[u8], signature: &str, public_key: &str) -> Result<(), String> {
    let key = VerifyingKey::from_bytes(&decode::<32>(public_key)?).map_err(|e| e.to_string())?;
    key.verify_strict(document, &Signature::from_bytes(&decode::<64>(signature)?)).map_err(|e| format!("configuration signature: {e}"))
}

pub fn sign(document: &[u8], private_key: &str) -> Result<String, String> {
    let key = SigningKey::from_bytes(&decode::<32>(private_key)?);
    Ok(hex(&key.sign(document).to_bytes()))
}

pub fn keypair() -> Result<(String, String), String> {
    let mut seed = [0; 32];
    getrandom::getrandom(&mut seed).map_err(|e| e.to_string())?;
    let key = SigningKey::from_bytes(&seed);
    Ok((hex(&seed), hex(&key.verifying_key().to_bytes())))
}
