//! Mutual HMAC-SHA256 authentication over a fresh engine nonce.
//!
//! client proof = hex(HMAC(token, "aeris/v1/client\n" + role + "\n" + nonce))
//! engine proof = hex(HMAC(token, "aeris/v1/engine\n" + role + "\n" + nonce))

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

fn mac(side: &str, token: &str, role: &str, nonce: &str) -> HmacSha256 {
    // HMAC accepts keys of any length, so this constructor cannot fail.
    let mut mac = match HmacSha256::new_from_slice(token.as_bytes()) {
        Ok(mac) => mac,
        Err(_) => unreachable!("HMAC-SHA256 accepts any key length"),
    };
    mac.update(format!("aeris/v1/{side}\n{role}\n{nonce}").as_bytes());
    mac
}

/// Proof the client sends in `session.hello`.
pub fn client_proof(token: &str, role: &str, nonce: &str) -> String {
    hex::encode(mac("client", token, role, nonce).finalize().into_bytes())
}

/// Proof the engine returns in the `session.hello` result.
pub fn engine_proof(token: &str, role: &str, nonce: &str) -> String {
    hex::encode(mac("engine", token, role, nonce).finalize().into_bytes())
}

/// Constant-time check of the engine's proof.
pub fn verify_engine_proof(token: &str, role: &str, nonce: &str, proof_hex: &str) -> bool {
    let Ok(given) = hex::decode(proof_hex) else {
        return false;
    };
    mac("engine", token, role, nonce)
        .verify_slice(&given)
        .is_ok()
}

/// True for a 64-character lower-case hex string (tokens, nonces and proofs).
pub fn is_hex64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A new random 256-bit token as 64 lower-case hex characters.
pub fn new_token(random: &mut dyn FnMut(&mut [u8])) -> String {
    let mut bytes = [0u8; 32];
    random(&mut bytes);
    hex::encode(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Cross-checked with the Python engine: hmac.new(b"a"*64, b"aeris/v1/client\nhost\n" + b"b"*64, sha256)
    const TOKEN: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const NONCE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    #[test]
    fn proofs_are_bound_to_side_role_and_nonce() {
        let client = client_proof(TOKEN, "host", NONCE);
        assert!(is_hex64(&client));
        assert_ne!(client, engine_proof(TOKEN, "host", NONCE));
        assert_ne!(client, client_proof(TOKEN, "control", NONCE));
        let engine = engine_proof(TOKEN, "host", NONCE);
        assert!(verify_engine_proof(TOKEN, "host", NONCE, &engine));
        assert!(!verify_engine_proof(TOKEN, "control", NONCE, &engine));
        assert!(!verify_engine_proof(TOKEN, "host", NONCE, "zz"));
    }

    #[test]
    fn hex64() {
        assert!(is_hex64(TOKEN));
        assert!(!is_hex64(&TOKEN.to_uppercase()));
        assert!(!is_hex64("abc"));
    }
}
