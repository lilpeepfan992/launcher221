// msakeys.rs — local stand-in for the Minecraft Services profile keys.
// Why this exists (v5.1.7, the "game crashes" fix): the Horizon engine asks
// the discovery endpoints for the MSA public keys and for the player's
// profile key pair (the 1.19+ signed-chat certificate). With an ely.by or
// offline session the REAL api.minecraftservices.com has no such keys, and
// answering those endpoints with 404 made the engine log
//     Failed to request Minecraft Services public key
//     Failed to retrieve profile key pair: Other("Status: 404")
// right before "live features" and crash (the engine unwraps the key-pair
// fetch late in startup).
//
// v5.1.8 — the real fix for the SECOND report, the engine logging
//     Failed to retrieve profile key pair: Other("Malformed profile key pair response")
// v5.1.7 answered 200 with the FLAT POST /player/certificates shape (keys at
// the top level, refreshedAt), but the engine's parser — ground truth from
// the Horizon source, horizon_client_render::auth::parse_certificates —
// reads a NESTED document and bails on the first missed pointer:
//     /keyPair/privateKey       PEM private key (PKCS#8 or bare PKCS#1)
//     /keyPair/publicKey        PEM X.509 SPKI
//     /publicKeySignatureV2     base64 signature
//     /expiresAt                ISO-8601 ...Z
//     /refreshedAfter           ISO-8601 ...Z      (NOT refreshedAt!)
// /keyPair/* and /refreshedAfter were missing, so every fetch answered
// Malformed profile key pair response again. The body below carries BOTH
// shapes (nested + flat) and all three time fields, so every engine fork
// parses it and the signed-chat key chain works.
//
// The V2 signature now also matches what the engine actually verifies
// (secure_chat::ProfileKey::signed_by: SHA1withRSA over
// profile-uuid || expiresAt-millis || SPKI-DER), and /publickeys serves the
// SAME key, so a Horizon host that checks a joining player's key against its
// services keys accepts ours. ring 0.17 cannot sign with SHA-1, so signing
// moved to the `rsa` crate: PKCS#1 v1.5 over SHA-1 — exactly SHA1withRSA.
//
// The key is a launcher asset, not a secret: it only signs chat key pairs
// for locally emulated accounts.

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

/// v5.3.2: whole-second inverse of iso_from_unix — parses the launcher's own
/// ISO timestamps ("YYYY-MM-DDTHH:MM:SS(.fraction)?Z", fraction ignored).
/// Exists so the certificates body can be checked against its V2 signature
/// (the signature covers uuid || expiresAt-millis || key).
pub fn iso_to_unix_seconds(s: &str) -> i64 {
    let b = s.as_bytes();
    let num = |a: usize, n: usize| -> i64 {
        b.get(a..a + n)
            .and_then(|x| std::str::from_utf8(x).ok())
            .and_then(|x| x.parse::<i64>().ok())
            .unwrap_or(0)
    };
    let (y, mo, d) = (num(0, 4), num(5, 2), num(8, 2));
    let (h, mi, sec) = (num(11, 2), num(14, 2), num(17, 2));
    // days_from_civil (Howard Hinnant) — inverse of civil_from_days above
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = if y2 >= 0 { y2 / 400 } else { (y2 - 399) / 400 };
    let yoe = y2 - era * 400;
    let mp = if mo > 2 { mo - 3 } else { mo + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    days * 86400 + h * 3600 + mi * 60 + sec
}

fn now_unix() -> (i64, u32) {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    (d.as_secs() as i64, d.subsec_nanos())
}

/// Profile keys live 36 hours in vanilla — mirror that.
/// v5.3.2: the signature and the expiresAt field MUST come from the same
/// timestamp: they used to be computed in two separate `now()` calls, and
/// when those straddled a second boundary the engine rejected the V2
/// signature it had just been served ("Invalid profile public key signature"
/// once in a while on join). Callers take ONE expires_seconds() and pass it
/// to both v2_signed_payload() and iso_from_unix().
pub fn expires_seconds() -> i64 {
    let (s, _) = now_unix();
    s + 36 * 3600
}
pub fn expires_at_from(expires_s: i64) -> String {
    iso_from_unix(expires_s, 0)
}
pub fn refreshed_at_iso() -> String {
    let (s, n) = now_unix();
    iso_from_unix(s, n)
}
/// Engine refresh point (refreshedAfter): half a day out. The engine refetches
/// on a join once refreshedAfter has passed, so keep it comfortably inside the
/// 36-hour expiry but not "now" (which would refetch on every join).
pub fn refreshed_after_iso() -> String {
    let (s, n) = now_unix();
    iso_from_unix(s + 24 * 3600, n)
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

/// SHA1withRSA (PKCS#1 v1.5 over the SHA-1 digest) — the signature form the
/// Horizon engine and vanilla both verify. ring 0.17 has no SHA-1 signer, so
/// this uses the `rsa` crate.
fn sha1_with_rsa(message: &[u8]) -> Option<Vec<u8>> {
    use rsa::pkcs8::DecodePrivateKey;
    use rsa::pkcs1v15::SigningKey;
    use rsa::signature::{Signer, SignatureEncoding};
    let key = rsa::RsaPrivateKey::from_pkcs8_der(&priv_pkcs8_der()).ok()?;
    let sk = SigningKey::<sha1::Sha1>::new(key);
    Some(sk.sign(message).to_vec())
}

/// The V2 signature payload the engine verifies
/// (secure_chat::ProfileKey::signed_payload): uuid || expiresAt-millis || key.
pub fn v2_signed_payload(uuid: &str, expires_s: i64) -> Vec<u8> {
    let mut msg = Vec::with_capacity(24 + pub_spki_der().len());
    msg.extend_from_slice(&uuid_bytes(uuid));
    msg.extend_from_slice(&(expires_s as u64 * 1000).to_be_bytes());
    msg.extend_from_slice(&pub_spki_der());
    msg
}

/// V2: SHA1withRSA over uuid || expiresAt-millis || SPKI-DER.
/// NOTE (v5.3.2): production callers must build the payload with the SAME
/// expires_s they put into the body's expiresAt — see certificates_json.
fn sign_v2(uuid: &str) -> Option<Vec<u8>> {
    sha1_with_rsa(&v2_signed_payload(uuid, expires_seconds()))
}

/// Legacy V1: SHA1withRSA over the SPKI DER — vanilla's original
/// publicKeySignature form.
fn sign_v1() -> Option<Vec<u8>> {
    sha1_with_rsa(&pub_spki_der())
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
/// key signature). We serve OUR key so the signature chain closes.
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
/// key pair in the shape horizon_client_render::auth::parse_certificates
/// reads: a nested keyPair object plus refreshedAfter. The flat top-level
/// fields (the real POST /player/certificates shape) are kept alongside so
/// any other engine fork still finds the material where v5.1.7 put it.
pub fn certificates_json(uuid: &str) -> Vec<u8> {
    // v5.3.2: one expiry timestamp for the signature AND the body field —
    // they used to come from two separate now() reads and disagreed by one
    // second whenever a second boundary was crossed between them, which made
    // the engine reject the key it had just received.
    let expires_s = expires_seconds();
    let v2 = sha1_with_rsa(&v2_signed_payload(uuid, expires_s)).unwrap_or_default();
    let v1 = sign_v1().unwrap_or_default();
    let priv_pem = pem("PRIVATE KEY", &priv_pkcs8_der());
    let pub_pem = pem("PUBLIC KEY", &pub_spki_der());
    let j = serde_json::json!({
        "keyPair": {
            "privateKey": priv_pem,
            "publicKey": pub_pem
        },
        "publicKeySignature": b64e(&v1),
        "publicKeySignatureV2": b64e(&v2),
        "expiresAt": expires_at_from(expires_s),
        "refreshedAfter": refreshed_after_iso(),
        // flat shape (v5.1.7 compatibility)
        "publicKey": pub_pem,
        "privateKey": priv_pem,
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

    #[test]
    fn v2_signature_is_sha1_with_rsa_over_uuid_expires_key() {
        use rsa::pkcs8::DecodePublicKey;
        use rsa::pkcs1v15::{Signature, VerifyingKey};
        use rsa::signature::Verifier;
        let uuid = crate::util::offline_uuid("TestPlayer21");
        // v5.3.2: the payload is built ONCE and the same bytes are signed and
        // verified — the old form called v2_signed_payload() twice, and the
        // two reads of now() disagreed by one second ~every few runs
        // (second-granularity expiry), making this test (and, worse, the
        // real certificates body) flaky.
        let msg = v2_signed_payload(&uuid, expires_seconds());
        let sig_bytes = sha1_with_rsa(&msg).expect("v2 signature");
        assert_eq!(sig_bytes.len(), 512, "RSA-4096 signature must be 512 bytes");
        let pubk = rsa::RsaPublicKey::from_public_key_der(&pub_spki_der())
            .expect("the served SPKI must parse");
        VerifyingKey::<sha1::Sha1>::new(pubk)
            .verify(&msg,
                    &Signature::try_from(sig_bytes.as_slice()).expect("sig"))
            .expect("V2 SHA1withRSA signature must verify against the served key");
    }

    /// v5.3.2: the certificates body must embed the SAME expiry the V2
    /// signature was computed over — this is what used to disagree by one
    /// second when two now() reads straddled a second boundary.
    #[test]
    fn certificates_body_expires_match_the_v2_signature() {
        use rsa::pkcs8::DecodePublicKey;
        use rsa::pkcs1v15::{Signature, VerifyingKey};
        use rsa::signature::Verifier;
        let uuid = crate::util::offline_uuid("TestPlayer21");
        let body = certificates_json(&uuid);
        let j: serde_json::Value = serde_json::from_slice(&body).unwrap();
        // parse the embedded expiresAt back to unix millis
        let exp_iso = j["expiresAt"].as_str().unwrap();
        let exp_s = iso_to_unix_seconds(exp_iso);
        let pubk = rsa::RsaPublicKey::from_public_key_der(&pub_spki_der()).unwrap();
        let sig_b64 = j["publicKeySignatureV2"].as_str().unwrap();
        let sig = unbase64(sig_b64);
        VerifyingKey::<sha1::Sha1>::new(pubk)
            .verify(&v2_signed_payload(&uuid, exp_s),
                    &Signature::try_from(sig.as_slice()).expect("sig"))
            .expect("the served V2 signature must verify over the served expiresAt");
    }

    #[test]
    fn v1_signature_is_sha1_with_rsa_over_spki() {
        use rsa::pkcs8::DecodePublicKey;
        use rsa::pkcs1v15::{Signature, VerifyingKey};
        use rsa::signature::Verifier;
        let sig_bytes = sign_v1().expect("v1 signature");
        assert_eq!(sig_bytes.len(), 512, "RSA-4096 signature must be 512 bytes");
        let pubk = rsa::RsaPublicKey::from_public_key_der(&pub_spki_der())
            .expect("the served SPKI must parse");
        VerifyingKey::<sha1::Sha1>::new(pubk)
            .verify(&pub_spki_der(),
                    &Signature::try_from(sig_bytes.as_slice()).expect("sig"))
            .expect("V1 SHA1withRSA signature must verify");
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
        // the pointers the engine's parse_certificates reads
        assert!(c.pointer("/keyPair/publicKey").and_then(|v| v.as_str()).unwrap_or("")
                    .starts_with("-----BEGIN PUBLIC KEY-----"),
                "keyPair.publicKey must be PEM SPKI");
        let hdr: String = ["-----BEGIN ", "PRIVATE", " KEY", "-----"].concat();
        assert!(c.pointer("/keyPair/privateKey").and_then(|v| v.as_str()).unwrap_or("")
                    .starts_with(&hdr),
                "keyPair.privateKey must be PEM PKCS8");
        assert!(!c["publicKeySignatureV2"].as_str().unwrap_or("").is_empty(),
                "publicKeySignatureV2 must be present");
        assert!(!c["publicKeySignature"].as_str().unwrap_or("").is_empty(),
                "publicKeySignature must be present");
        assert_eq!(c["publicKeySignatureV2"].as_str().unwrap().len() % 4, 0);
        // engine timestamps
        assert!(c["expiresAt"].as_str().unwrap().ends_with('Z'));
        assert!(c["refreshedAfter"].as_str().unwrap().ends_with('Z'));
        assert!(c["expiresAt"].as_str().unwrap() > c["refreshedAfter"].as_str().unwrap(),
                "expiresAt must be after refreshedAfter");
        assert!(c.pointer("/refreshedAt").is_some(), "flat refreshedAt kept for older forks");
        // flat shape kept alongside the nested one
        assert_eq!(&c["publicKey"], c.pointer("/keyPair/publicKey").unwrap(),
                "flat and nested publicKey must match");
        assert_eq!(&c["privateKey"], c.pointer("/keyPair/privateKey").unwrap(),
                "flat and nested privateKey must match");
    }

    /// The engine's parse_instant (horizon_client_render::auth), ported 1:1:
    /// "2022-07-30T23:05:24.548227Z" -> epoch millis.
    fn engine_parse_instant(text: &str) -> Option<i64> {
        let text = text.strip_suffix('Z')?;
        let (date, time) = text.split_once('T')?;
        let mut date = date.splitn(3, '-').map(|p| p.parse::<i64>().ok());
        let (y, m, d) = (date.next()??, date.next()??, date.next()??);
        let (hms, fraction) = time.split_once('.').unwrap_or((time, ""));
        let mut hms = hms.splitn(3, ':').map(|p| p.parse::<i64>().ok());
        let (h, min, s) = (hms.next()??, hms.next()??, hms.next()??);
        if !(1..=12).contains(&m) || !(1..=31).contains(&d) || h > 23 || min > 59 || s > 60 {
            return None;
        }
        if !fraction.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let millis = format!("{fraction:0<3}")[..3].parse::<i64>().ok()?;
        let y = if m <= 2 { y - 1 } else { y };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        let days = era * 146_097 + doe - 719_468;
        Some(((days * 24 + h) * 60 + min) * 60_000 + s * 1000 + millis)
    }

    fn engine_now_millis() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }

    /// THE regression test: a 1:1 port of
    /// horizon_client_render::auth::parse_certificates over the body we
    /// serve. If this passes, the engine stops answering
    /// "Malformed profile key pair response".
    #[test]
    fn engine_parse_certificates_accepts_our_body() {
        use rsa::pkcs8::{DecodePrivateKey, DecodePublicKey};
        let uuid = crate::util::offline_uuid("TestPlayer21");
        let body = String::from_utf8(certificates_json(&uuid)).expect("body is utf8");

        let v: serde_json::Value = serde_json::from_str(&body).expect("json");
        let field = |path: &str| v.pointer(path).and_then(|s| s.as_str());
        // engine pem_der: base64 between the armour lines
        let pem_der = |pem: &str| -> Option<Vec<u8>> {
            let body: String = pem.lines()
                .filter(|l| !l.starts_with("-----"))
                .flat_map(|l| l.chars().filter(|c| !c.is_whitespace()))
                .collect();
            Some(unbase64(&body))
        };

        // /keyPair/privateKey — PKCS#8 PrivateKeyInfo (engine from_der)
        let priv_der = pem_der(field("/keyPair/privateKey")
            .expect("/keyPair/privateKey pointer")).expect("pkcs8 der decodes");
        let private = rsa::RsaPrivateKey::from_pkcs8_der(&priv_der)
            .expect("private key parses");
        // /keyPair/publicKey — X.509 SPKI (engine from_der) and key-match check
        let key = pem_der(field("/keyPair/publicKey")
            .expect("/keyPair/publicKey pointer")).expect("spki der decodes");
        let pubk = rsa::RsaPublicKey::from_public_key_der(&key).expect("public key parses");
        assert_eq!(pubk, private.to_public_key(),
                "the private key must be the public key's other half");
        // /publicKeySignatureV2 — must base64-decode
        let sig = unbase64(field("/publicKeySignatureV2").expect("/publicKeySignatureV2 pointer"));
        assert_eq!(sig.len(), 512, "the engine sends this signature on the wire");
        // /expiresAt and /refreshedAfter — engine parse_instant
        let expires = engine_parse_instant(field("/expiresAt").expect("/expiresAt pointer"))
            .expect("expiresAt parses");
        let refreshed = engine_parse_instant(field("/refreshedAfter").expect("/refreshedAfter pointer"))
            .expect("refreshedAfter parses");
        // due_refresh(refreshed_after < now) must be false right after the fetch
        assert!(refreshed > engine_now_millis(),
                "refreshedAfter must be in the future, or the engine refetches every join");
        assert!(expires > refreshed, "the key must outlive its refresh point");
    }

    #[test]
    fn iso_clock_matches_epoch() {
        assert_eq!(iso_from_unix(0, 0), "1970-01-01T00:00:00.000000000Z");
        assert_eq!(iso_from_unix(1733556000, 500), "2024-12-07T07:20:00.000000500Z");
        // v5.3.2: the seconds inverse must round-trip both ways
        assert_eq!(iso_to_unix_seconds("2024-12-07T07:20:00.000000500Z"), 1733556000);
        assert_eq!(iso_to_unix_seconds(&iso_from_unix(1797123456, 0)), 1797123456);
    }
}
