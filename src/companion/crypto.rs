//! The companion's cryptography, all from Windows' own CNG (`bcrypt.dll`) and DPAPI, so Brim needs
//! no crypto crates: P-256 key agreement, SHA-256, HKDF-SHA256, AES-256-GCM and random bytes.
//! `docs/notes/android-companion.md` describes the handshake built on these.

use windows::Win32::Foundation::{HLOCAL, LocalFree, NTSTATUS};
use windows::Win32::Security::Cryptography::*;
use windows::core::{Error, Result};

/// A P-256 public key as the wire carries it: X then Y, 32 bytes each, big-endian.
pub type PublicKey = [u8; 64];

/// A CNG key handle, destroyed when dropped.
struct Key(BCRYPT_KEY_HANDLE);

// CNG key handles may be used from any thread; each link keeps its own.
unsafe impl Send for Key {}
unsafe impl Sync for Key {}

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = BCryptDestroyKey(self.0);
        }
    }
}

fn check(status: NTSTATUS) -> Result<()> {
    if status.is_ok() { Ok(()) } else { Err(Error::from_hresult(status.to_hresult())) }
}

/// Fill `buf` from the system's random number generator.
pub fn random(buf: &mut [u8]) {
    let status = unsafe { BCryptGenRandom(None, buf, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    assert!(status.is_ok(), "BCryptGenRandom failed");
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    let _ = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) };
    out
}

pub fn hmac(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    let _ = unsafe { BCryptHash(BCRYPT_HMAC_SHA256_ALG_HANDLE, Some(key), data, &mut out) };
    out
}

/// HKDF-SHA256 (RFC 5869): `len` bytes from `ikm`, salted with `salt` and bound to `info`.
pub fn hkdf(salt: &[u8], ikm: &[u8], info: &[u8], len: usize) -> Vec<u8> {
    let prk = hmac(salt, ikm);
    let mut out = Vec::with_capacity(len);
    let mut block: Vec<u8> = Vec::new();
    let mut n = 1u8;
    while out.len() < len {
        let mut input = block.clone();
        input.extend_from_slice(info);
        input.push(n);
        block = hmac(&prk, &input).to_vec();
        out.extend_from_slice(&block);
        n += 1;
    }
    out.truncate(len);
    out
}

/// A P-256 key pair for key agreement.
pub struct KeyPair {
    key: Key,
    pub public: PublicKey,
}

impl KeyPair {
    pub fn generate() -> Result<Self> {
        unsafe {
            let mut h = BCRYPT_KEY_HANDLE::default();
            check(BCryptGenerateKeyPair(BCRYPT_ECDH_P256_ALG_HANDLE, &mut h, 256, 0))?;
            let key = Key(h);
            check(BCryptFinalizeKeyPair(key.0, 0))?;
            let public = export(&key, BCRYPT_ECCPUBLIC_BLOB)?[8..72].try_into().unwrap();
            Ok(Self { key, public })
        }
    }

    /// The private key as 96 bytes (X, Y, d), for keeping on disk under DPAPI.
    pub fn private_bytes(&self) -> Result<Vec<u8>> {
        Ok(export(&self.key, BCRYPT_ECCPRIVATE_BLOB)?[8..].to_vec())
    }

    pub fn from_private(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != 96 {
            return Err(Error::empty());
        }
        let mut blob = blob_header(BCRYPT_ECDH_PRIVATE_P256_MAGIC);
        blob.extend_from_slice(bytes);
        let key = import(BCRYPT_ECCPRIVATE_BLOB, &blob)?;
        Ok(Self { key, public: bytes[..64].try_into().unwrap() })
    }

    /// The shared secret with `peer` (the X coordinate, big-endian), or an error if `peer` isn't a
    /// point on the curve.
    pub fn agree(&self, peer: &PublicKey) -> Result<[u8; 32]> {
        let mut blob = blob_header(BCRYPT_ECDH_PUBLIC_P256_MAGIC);
        blob.extend_from_slice(peer);
        let other = import(BCRYPT_ECCPUBLIC_BLOB, &blob)?;
        unsafe {
            let mut secret = BCRYPT_SECRET_HANDLE::default();
            check(BCryptSecretAgreement(self.key.0, other.0, &mut secret, 0))?;
            let mut out = [0u8; 32];
            let mut len = 0u32;
            let status = BCryptDeriveKey(secret, BCRYPT_KDF_RAW_SECRET, None, Some(&mut out), &mut len, 0);
            let _ = BCryptDestroySecret(secret);
            check(status)?;
            // CNG hands the raw secret back little-endian; everyone else uses big-endian.
            out.reverse();
            Ok(out)
        }
    }
}

fn blob_header(magic: u32) -> Vec<u8> {
    let mut b = magic.to_le_bytes().to_vec();
    b.extend_from_slice(&32u32.to_le_bytes());
    b
}

fn import(kind: windows::core::PCWSTR, blob: &[u8]) -> Result<Key> {
    unsafe {
        let mut h = BCRYPT_KEY_HANDLE::default();
        check(BCryptImportKeyPair(BCRYPT_ECDH_P256_ALG_HANDLE, None, kind, &mut h, blob, 0))?;
        Ok(Key(h))
    }
}

fn export(key: &Key, kind: windows::core::PCWSTR) -> Result<Vec<u8>> {
    unsafe {
        let mut len = 0u32;
        check(BCryptExportKey(key.0, None, kind, None, &mut len, 0))?;
        let mut out = vec![0u8; len as usize];
        check(BCryptExportKey(key.0, None, kind, Some(&mut out), &mut len, 0))?;
        out.truncate(len as usize);
        Ok(out)
    }
}

/// One direction of a sealed channel: AES-256-GCM with a counter nonce that never repeats.
pub struct Seal {
    key: Key,
    counter: u64,
}

pub const TAG: usize = 16;

impl Seal {
    pub fn new(secret: &[u8]) -> Result<Self> {
        unsafe {
            let mut h = BCRYPT_KEY_HANDLE::default();
            check(BCryptGenerateSymmetricKey(BCRYPT_AES_GCM_ALG_HANDLE, &mut h, None, secret, 0))?;
            Ok(Self { key: Key(h), counter: 0 })
        }
    }

    fn nonce(&mut self) -> [u8; 12] {
        let mut n = [0u8; 12];
        n[4..].copy_from_slice(&self.counter.to_be_bytes());
        self.counter += 1;
        n
    }

    /// Encrypt `plain`; the tag goes on the end.
    pub fn seal(&mut self, plain: &[u8]) -> Result<Vec<u8>> {
        let mut nonce = self.nonce();
        let mut tag = [0u8; TAG];
        let info = mode_info(&mut nonce, &mut tag);
        let mut out = vec![0u8; plain.len() + TAG];
        let mut len = 0u32;
        unsafe {
            check(BCryptEncrypt(self.key.0, Some(plain), Some(&info as *const _ as _), None, Some(&mut out[..plain.len()]), &mut len, BCRYPT_FLAGS(0)))?;
        }
        out[plain.len()..].copy_from_slice(&tag);
        Ok(out)
    }

    /// Decrypt and check a sealed frame; an error if it was tampered with or is out of order.
    pub fn open(&mut self, sealed: &[u8]) -> Result<Vec<u8>> {
        if sealed.len() < TAG {
            return Err(Error::empty());
        }
        let (body, tag) = sealed.split_at(sealed.len() - TAG);
        let mut nonce = self.nonce();
        let mut tag: [u8; TAG] = tag.try_into().unwrap();
        let info = mode_info(&mut nonce, &mut tag);
        let mut out = vec![0u8; body.len()];
        let mut len = 0u32;
        unsafe {
            check(BCryptDecrypt(self.key.0, Some(body), Some(&info as *const _ as _), None, Some(&mut out), &mut len, BCRYPT_FLAGS(0)))?;
        }
        Ok(out)
    }
}

fn mode_info(nonce: &mut [u8; 12], tag: &mut [u8; TAG]) -> BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
    BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
        cbSize: size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
        dwInfoVersion: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
        pbNonce: nonce.as_mut_ptr(),
        cbNonce: 12,
        pbTag: tag.as_mut_ptr(),
        cbTag: TAG as u32,
        ..Default::default()
    }
}

/// Encrypt `data` so only this Windows user can read it back.
pub fn protect(data: &[u8]) -> Result<Vec<u8>> {
    dpapi(data, true)
}

pub fn unprotect(data: &[u8]) -> Result<Vec<u8>> {
    dpapi(data, false)
}

fn dpapi(data: &[u8], seal: bool) -> Result<Vec<u8>> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        if seal {
            CryptProtectData(&input, windows::core::w!("Brim companion"), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)?;
        } else {
            CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)?;
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as _)));
        Ok(bytes)
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Base64url without padding, as the QR code and the handshake carry keys.
pub fn b64(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | (b as u32) << (16 - 8 * i));
        for i in 0..chunk.len() + 1 {
            out.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

/// Base64 or base64url, padded or not.
pub fn unb64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hkdf_matches_rfc5869_case_1() {
        let ikm = [0x0bu8; 22];
        let salt: Vec<u8> = (0x00..=0x0c).collect();
        let info: Vec<u8> = (0xf0..=0xf9).collect();
        let okm = hkdf(&salt, &ikm, &info, 42);
        let hex: String = okm.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865");
    }

    #[test]
    fn agreement_and_seal_round_trip() {
        let (a, b) = (KeyPair::generate().unwrap(), KeyPair::generate().unwrap());
        assert_eq!(a.agree(&b.public).unwrap(), b.agree(&a.public).unwrap());
        let again = KeyPair::from_private(&a.private_bytes().unwrap()).unwrap();
        assert_eq!(again.agree(&b.public).unwrap(), b.agree(&a.public).unwrap());
        let key = [7u8; 32];
        let (mut tx, mut rx) = (Seal::new(&key).unwrap(), Seal::new(&key).unwrap());
        for msg in [&b"hello"[..], b"second frame"] {
            assert_eq!(rx.open(&tx.seal(msg).unwrap()).unwrap(), msg);
        }
        let mut bad = tx.seal(b"x").unwrap();
        bad[0] ^= 1;
        assert!(rx.open(&bad).is_err());
    }

    /// `protocol/vectors/handshake.json`, a string field by name. The file is flat, so this is enough.
    fn vector(name: &str) -> &'static str {
        let json = include_str!("../../protocol/vectors/handshake.json");
        let at = json.find(&format!("\"{name}\": \"")).unwrap_or_else(|| panic!("no {name} in handshake.json")) + name.len() + 5;
        &json[at..at + json[at..].find('"').unwrap()]
    }

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    fn pair_from(prefix: &str) -> KeyPair {
        let mut bytes = unhex(vector(&format!("{prefix}_pub")));
        bytes.extend(unhex(vector(&format!("{prefix}_d"))));
        KeyPair::from_private(&bytes).unwrap()
    }

    /// The handshake as Brim's `serve` runs it, against the shared vectors the app's tests read too.
    #[test]
    fn handshake_matches_the_protocol_vectors() {
        let (phone, brim) = (pair_from("phone_static"), pair_from("brim_static"));
        for mode in ["pair", "resume"] {
            let v = |name: &str| vector(&format!("{mode}_{name}"));
            let (e, f) = (pair_from(&format!("{mode}_phone_ephemeral")), pair_from(&format!("{mode}_brim_ephemeral")));
            let mut ikm = f.agree(&e.public).unwrap().to_vec();
            ikm.extend_from_slice(&brim.agree(&e.public).unwrap());
            ikm.extend_from_slice(&f.agree(&phone.public).unwrap());
            assert_eq!(ikm, unhex(&format!("{}{}{}", v("ee"), v("es"), v("se"))), "{mode}: shared secrets");
            let mut transcript = b"brim-companion/1".to_vec();
            for k in [&phone.public, &e.public, &brim.public, &f.public] {
                transcript.extend_from_slice(k);
            }
            assert_eq!(transcript, unhex(v("transcript")));
            let okm = hkdf(&unhex(v("psk")), &ikm, &sha256(&transcript), 96);
            assert_eq!(okm, unhex(v("okm")), "{mode}: okm");
            let mut up = Seal::new(&okm[..32]).unwrap();
            assert_eq!(up.open(&unhex(v("hello_sealed"))).unwrap(), v("hello_text").as_bytes());
            assert_eq!(up.open(&unhex(v("ping_sealed"))).unwrap(), v("ping_text").as_bytes());
            let mut down = Seal::new(&okm[32..64]).unwrap();
            assert_eq!(down.seal(v("welcome_text").as_bytes()).unwrap(), unhex(v("welcome_sealed")));
        }
        assert_eq!(vector("resume_psk"), vector("pair_pair_key"));
    }

    #[test]
    fn rejects_points_off_the_curve() {
        let a = KeyPair::generate().unwrap();
        assert!(a.agree(&[1u8; 64]).is_err());
    }

    #[test]
    fn base64_round_trip() {
        for n in 0..10 {
            let data: Vec<u8> = (0..n).map(|i| (i * 37) as u8).collect();
            assert_eq!(unb64(&b64(&data)).unwrap(), data);
        }
        assert_eq!(b64(b"\xfb\xff"), "-_8");
    }

    #[test]
    fn dpapi_round_trip() {
        assert_eq!(unprotect(&protect(b"secret").unwrap()).unwrap(), b"secret");
    }
}
