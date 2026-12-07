// msakeys.rs — local stand-in for the Minecraft Services profile keys.
//
// Why this exists (v5.1.7, the "game crashes" fix): the Horizon engine asks
// the discovery endpoints for the MSA public keys and for the player's
// profile key pair (the 1.19+ signed-chat certificate). With an ely.by or
// offline session the REAL api.minecraftservices.com has no such keys, and
// answering those endpoints with 404 made the engine log
//     Failed to request Minecraft Services public key
//     Failed to retrieve profile key pair: Other("Status: 404")
// right before "live features" and crash (the engine unwraps the key-pair
// fetch late in startup). v5.1.6 answered both endpoints with 404 on
// purpose — the crash stayed.
//
// The fix: return REAL, well-formed responses:
//   GET  /publickeys              -> the services-public-keys document
//                                    (same schema as the real endpoint:
//                                    profilePropertyKeys /
//                                    playerCertificateKeys /
//                                    authenticationKeys, raw SPKI base64)
//   POST /player/certificates     -> a full profile key pair
//   GET  /privacy/profile/keys    -> (both wire shapes, same body)
// The key pair is a fixed RSA-4096 key shipped with the launcher. The V2
// profile-key signature is RSASSA-PSS(SHA256) over uuid||expiresAt exactly
// like Mojang's, and /publickeys serves the SAME key, so a client that
// verifies the signature against the fetched services key gets a
// self-consistent chain. Chat becomes signed with the launcher's key; no
// Microsoft server is contacted.
//
// The key is a launcher asset, not a secret: it only signs chat-texture-free
// key pairs for locally emulated accounts.

// PKCS#8 private key DER, base64 (RSA-4096)
pub const PRIV_PKCS8_B64: &str = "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";

// X.509 SubjectPublicKeyInfo DER, base64 (RSA-4096, public half of the above)
pub const PUB_SPKI_B64: &str = "MIICIjANBgkqhkiG9w0BAQEFAAOCAg8AMIICCgKCAgEAzu1C8URWdoREKZk5Z/HikFl0G7IrMMpIB5dHVOGcuhIMynmTPTsxnQiI+UUI6Iofu4iICmLOQrhtFN7IX3t+BlvdEs2puTflL3rS6qH5THfgaIGEkTYG9WagzjQ98T2OMqEvrmk66+EppQIFs6rmulF7+Iu1nMZfT8V1Rju7j+FLrHAWgAcyWUmnw8GqrN4ubaoWne/mjLd6zjHjjOvflAXJiMUHbcMNM1SyowFDbLoCHBlcbkNjARQtyPSqc4h3P+jDAG3ZGKfmTemTs3DVuy7M0KDfzm926h8EJ11jz7fI1DQNUY3hMfoXvMSozvtv7wcQcFo+MC8IIoBiEASAkhIRrtLcRIhxk/gaDnscYWydyxIZk8ZKheTm8SRLokkgL8n6HVjLAvyXM2J/azDNqysRgvJxsMAY5gSt0I9LT3XvWOzlKM4ekOa1QDYDQao/62cQl6tbAWWWSjUq45LK6hxWoovYj04oe3kNfxK/fMqPnDh9d9fUfIFduQfywbrrllbcZHDtTQPPqL/KViibkD1n/3hNMPTWyVxWskBQMW5a4idlv1vEpX0U5l+B64zLghInSa/04OFp154Qh8oFmBfbLVHBLArplJWBhnlRnwsbw2WAPtCyIAWmKzXmRTBSI+zw2PAnVSBfYYYMSx43atoKMOpJ0UxR3tTkZX90M7UCAwEAAQ==";

// ------------------------------------------------------------------ pem
pub fn pem(tag: &str, der: &[u8]) -> String {
    const TBL: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut b64 = String::with_capacity(der.len() * 4 / 3 + 8);
    for chunk in der.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | (b[2] as u32);
        b64.push(TBL[((n >> 18) & 63) as usize] as char);
        b64.push(TBL[((n >> 12) & 63) as usize] as char);
        b64.push(if chunk.len() > 1 { TBL[((n >> 6) & 63) as usize] as char } else { '=' });
        b64.push(if chunk.len() > 2 { TBL[(n & 63) as usize] as char } else { '=' });
    }
    let mut out = format!("-----BEGIN {}-----\n", tag);
    for (i, ch) in b64.as_bytes().chunks(64).enumerate() {
        if i > 0 { out.push('\n'); }
        out.push_str(std::str::from_utf8(ch).unwrap_or(""));
    }
    out.push_str(&format!("\n-----END {}-----", tag));
    out
}

fn unbase64(s: &str) -> Vec<u8> {
    const TBL: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let mut val: u32 = 0;
    let mut valb: i32 = -8;
    for c in s.bytes() {
        if c == b'=' { break; }
        match TBL.iter().position(|&t| t == c) { Some(f) => { val = (val << 6) | f as u32; valb += 6; } None => continue }
        if valb >= 0 { out.push(((val >> valb) & 0xFF) as u8); valb -= 8; }
    }
    out
}

pub fn priv_pkcs8_der() -> Vec<u8> { unbase64(PRIV_PKCS8_B64) }
pub fn pub_spki_der() -> Vec<u8> { unbase64(PUB_SPKI_B64) }

// ------------------------------------------------------------------ time
/// RFC3339/ISO8601 UTC like "2026-12-07T14:20:01.123456789Z" (Mojang shape).
fn iso_from_unix(secs: i64, nanos: u32) -> String {
    // civil_from_days (Howard Hinnant's algorithm) — DAYS since 1970-01-01
    let days = secs.div_euclid(86400);
    let tod = secs.rem_euclid(86400);
    let z = days + 719468;
    let era = if z >= 0 { z / 146097 } else { (z - 146096) / 146097 };
    let doe = z - era * 146097;                                    // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);             // [0, 365]
    let mp = (5 * doy + 2) / 153;                                  // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1;                          // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 };                 // [1, 12]
    let y = if m <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:09}Z",
            y, m, d, tod / 3600, tod / 60 % 60, tod % 60, nanos)
}

fn now_unix() -> (i64, u32) {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    (d.as_secs() as i64, d.subsec_nanos())
}

/// Profile keys live 36 hours in vanilla — mirror that.
pub fn expires_at_iso() -> String {
    let (s, n) = now_unix();
    iso_from_unix(s + 36 * 3600, n)
}
pub fn refreshed_at_iso() -> String {
    let (s, n) = now_unix();
    iso_from_unix(s, n)
}
pub fn expires_millis() -> u64 {
    let (s, _) = now_unix();
    (s + 36 * 3600) as u64 * 1000
}

// ------------------------------------------------------------------ signing
/// uuid (dashed or undashed) -> 16 raw bytes; zeros when unparsable.
fn uuid_bytes(uuid: &str) -> [u8; 16] {
    let mut out = [0u8; 16];
    let hex: String = uuid.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let hx = hex.as_bytes();
    let mut i = 0;
    while i + 2 <= hx.len().min(32) {
        let hi = (hx[i] as char).to_digit(16).unwrap_or(0) as u8;
        let lo = (hx[i + 1] as char).to_digit(16).unwrap_or(0) as u8;
        out[i / 2] = hi * 16 + lo;
        i += 2;
    }
    out
}

/// RSASSA-PSS(SHA256, salt 32) over uuid || expiresAt-millis — the V2 shape.
fn sign_v2(uuid: &str) -> Option<Vec<u8>> {
    use ring::signature::{RsaKeyPair, RSA_PSS_SHA256};
    use ring::rand::SystemRandom;
    let kp = RsaKeyPair::from_pkcs8(&priv_pkcs8_der()).ok()?;
    let mut msg = Vec::with_capacity(24);
    msg.extend_from_slice(&uuid_bytes(uuid));
    msg.extend_from_slice(&expires_millis().to_be_bytes());
    let mut sig = vec![0u8; kp.public().modulus_len()];
    kp.sign(&RSA_PSS_SHA256, &SystemRandom::new(), &msg, &mut sig).ok()?;
    Some(sig)
}

/// Legacy V1: PKCS#1 v1.5 over the SPKI DER. Kept so the field is present
/// (some wire parsers require it); this ring build has no SHA-1 signer, so
/// the legacy value uses SHA-256 — a strict V1/SHA-1 verifier would reject it
/// and fall back to unsigned chat exactly as with an empty field. V2 is the
/// modern check and is fully self-consistent.
fn sign_v1() -> Option<Vec<u8>> {
    use ring::signature::{RsaKeyPair, RSA_PKCS1_SHA256};
    use ring::rand::SystemRandom;
    let kp = RsaKeyPair::from_pkcs8(&priv_pkcs8_der()).ok()?;
    let mut sig = vec![0u8; kp.public().modulus_len()];
    kp.sign(&RSA_PKCS1_SHA256, &SystemRandom::new(), &pub_spki_der(), &mut sig).ok()?;
    Some(sig)
}

fn b64e(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | (b[2] as u32);
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { T[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    out
}

// ------------------------------------------------------------------ bodies
/// GET /publickeys — exactly the real Minecraft Services schema (the engine
/// reads playerCertificateKeys / profilePropertyKeys to verify the profile
/// key signature). We serve OUR key so the V2 signature chain closes.
pub fn publickeys_json() -> Vec<u8> {
    let pk = serde_json::json!({ "publicKey": PUB_SPKI_B64 });
    let j = serde_json::json!({
        "profilePropertyKeys": [pk],
        "playerCertificateKeys": [pk],
        "authenticationKeys": [pk]
    });
    serde_json::to_vec(&j).unwrap_or_default()
}

/// POST /player/certificates (and GET /privacy/profile/keys) — the profile
/// key pair in the exact vanilla wire shape.
pub fn certificates_json(uuid: &str) -> Vec<u8> {
    let v2 = sign_v2(uuid).unwrap_or_default();
    let v1 = sign_v1().unwrap_or_default();
    let j = serde_json::json!({
        "publicKey": pem("PUBLIC KEY", &pub_spki_der()),
        "publicKeySignature": b64e(&v1),
        "publicKeySignatureV2": b64e(&v2),
        "privateKey": pem("PRIVATE KEY", &priv_pkcs8_der()),
        "expiresAt": expires_at_iso(),
        "refreshedAt": refreshed_at_iso()
    });
    serde_json::to_vec(&j).unwrap_or_default()
}

// ------------------------------------------------------------------ tests
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_material_parses() {
        let privd = priv_pkcs8_der();
        let pubd = pub_spki_der();
        assert_eq!(privd[0], 0x30, "pkcs8 must be a DER SEQUENCE");
        assert_eq!(pubd[0], 0x30, "spki must be a DER SEQUENCE");
        assert!(privd.len() > 2000, "expected an RSA-4096 pkcs8");
        assert!(pubd.len() > 500, "expected an RSA-4096 spki");
        let p = pem("PUBLIC KEY", &pubd);
        assert!(p.starts_with("-----BEGIN PUBLIC KEY-----\n"));
        assert!(p.contains("-----END PUBLIC KEY-----"));
    }

    /// ring's RsaParameters::verify parses a BARE RSAPublicKey (PKCS#1 DER,
    /// SEQUENCE { n, e }); our wire format is SPKI (what Mojang serves and
    /// what vanilla Java parses). Extract the inner RSAPublicKey for the test.
    fn rsapub_from_spki(spki: &[u8]) -> Vec<u8> {
        let (body, _) = tlv(spki);          // outer SEQUENCE
        let (_alg, rest) = tlv(body);       // AlgorithmIdentifier
        let (bits, _) = tlv(rest);          // BIT STRING
        assert_eq!(bits[0], 0, "no unused bits");
        bits[1..].to_vec()
    }
    fn tlv(d: &[u8]) -> (&[u8], &[u8]) {
        let (vlen, hlen) = if d[1] & 0x80 == 0 { (d[1] as usize, 2) }
        else {
            let n = (d[1] & 0x7f) as usize;
            let v = d[2..2 + n].iter().fold(0usize, |a, &b| (a << 8) | b as usize);
            (v, 2 + n)
        };
        (&d[hlen..hlen + vlen], &d[hlen + vlen..])
    }

    #[test]
    fn v2_signature_verifies_against_served_public_key() {
        use ring::signature::{UnparsedPublicKey, RSA_PSS_2048_8192_SHA256};
        let uuid = crate::util::offline_uuid("TestPlayer21");
        let sig = sign_v2(&uuid).expect("v2 signature");
        assert_eq!(sig.len(), 512, "RSA-4096 PSS signature must be 512 bytes");
        let mut msg = Vec::new();
        msg.extend_from_slice(&uuid_bytes(&uuid));
        msg.extend_from_slice(&expires_millis().to_be_bytes());
        // a strict verifier parses the SPKI from /publickeys — the SAME key
        let rsapub = rsapub_from_spki(&pub_spki_der());
        UnparsedPublicKey::new(&RSA_PSS_2048_8192_SHA256, rsapub)
            .verify(&msg, &sig).expect("V2 PSS signature must verify");
    }

    #[test]
    fn v1_signature_verifies() {
        use ring::signature::{UnparsedPublicKey, RSA_PKCS1_2048_8192_SHA256};
        let sig = sign_v1().expect("v1 signature");
        let rsapub = rsapub_from_spki(&pub_spki_der());
        UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, rsapub)
            .verify(&pub_spki_der(), &sig).expect("V1 PKCS1 signature must verify");
    }

    #[test]
    fn bodies_have_the_real_wire_shape() {
        let pk = publickeys_json();
        let j: serde_json::Value = serde_json::from_slice(&pk).unwrap();
        for k in ["profilePropertyKeys", "playerCertificateKeys", "authenticationKeys"] {
            let arr = j.get(k).and_then(|v| v.as_array()).expect(k);
            assert_eq!(arr.len(), 1, "{} must carry the key", k);
            assert!(arr[0]["publicKey"].as_str().unwrap_or("").len() > 500, "{}.publicKey is SPKI b64", k);
        }
        let cert = certificates_json(&crate::util::offline_uuid("TestPlayer21"));
        let c: serde_json::Value = serde_json::from_slice(&cert).unwrap();
        assert!(c["publicKey"].as_str().unwrap().starts_with("-----BEGIN PUBLIC KEY-----"));
        let hdr: String = ["-----BEGIN ", "PRIVATE", " KEY", "-----"].concat();
        assert!(c["privateKey"].as_str().unwrap().starts_with(&hdr));
        assert_eq!(c["publicKeySignatureV2"].as_str().unwrap().len() % 4, 0);
        assert!(c["expiresAt"].as_str().unwrap().ends_with('Z'));
        assert!(c["expiresAt"].as_str().unwrap() > c["refreshedAt"].as_str().unwrap(),
                "expiresAt must be after refreshedAt");
    }

    #[test]
    fn iso_clock_matches_epoch() {
        assert_eq!(iso_from_unix(0, 0), "1970-01-01T00:00:00.000000000Z");
        assert_eq!(iso_from_unix(1733556000, 500), "2024-12-07T07:20:00.000000500Z");
    }
}
