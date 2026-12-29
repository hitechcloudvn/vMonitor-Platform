use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit, Nonce};
use anyhow::{anyhow, bail, Context, Result};
use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha2::{Digest, Sha256};

pub struct Sealer(Aes256Gcm);

impl Sealer {
    pub fn new(hex_key: &str) -> Result<Self> {
        let key = hex::decode(hex_key.trim()).context("VM_MASTER_KEY phải là chuỗi hex")?;
        if key.len() != 32 {
            bail!("VM_MASTER_KEY phải dài 32 byte (64 ký tự hex)");
        }
        Ok(Self(Aes256Gcm::new_from_slice(&key).map_err(|e| anyhow!("{e}"))?))
    }

    pub fn seal(&self, plain: &[u8]) -> Vec<u8> {
        let mut nonce = [0u8; 12];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let mut out = nonce.to_vec();
        out.extend(self.0.encrypt(Nonce::from_slice(&nonce), plain).expect("AES-GCM encrypt"));
        out
    }

    pub fn open(&self, data: &[u8]) -> Result<Vec<u8>> {
        if data.len() < 28 {
            bail!("dữ liệu mã hóa không hợp lệ");
        }
        self.0
            .decrypt(Nonce::from_slice(&data[..12]), &data[12..])
            .map_err(|_| anyhow!("không giải mã được, kiểm tra VM_MASTER_KEY"))
    }

    pub fn seal_json(&self, v: &impl serde::Serialize) -> Vec<u8> {
        self.seal(&serde_json::to_vec(v).expect("serialize"))
    }

    pub fn open_json<T: serde::de::DeserializeOwned>(&self, data: &[u8]) -> Result<T> {
        Ok(serde_json::from_slice(&self.open(data)?)?)
    }
}

/// Sinh token ngẫu nhiên 256 bit có tiền tố nhận dạng.
pub fn token(prefix: &str) -> String {
    let mut b = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut b);
    format!("{prefix}{}", hex::encode(b))
}

pub fn hash_token(t: &str) -> Vec<u8> {
    Sha256::digest(t.as_bytes()).to_vec()
}

/// Phần đầu token hiển thị cho người dùng nhận dạng.
pub fn token_hint(t: &str) -> String {
    t.chars().take(12).collect()
}

pub fn hash_password(p: &str) -> Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    Ok(Argon2::default().hash_password(p.as_bytes(), &salt).map_err(|e| anyhow!("{e}"))?.to_string())
}

pub fn verify_password(p: &str, hash: &str) -> bool {
    PasswordHash::new(hash)
        .map(|h| Argon2::default().verify_password(p.as_bytes(), &h).is_ok())
        .unwrap_or(false)
}

pub fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("hmac");
    m.update(data);
    m.finalize().into_bytes().to_vec()
}

const B32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

pub fn base32(data: &[u8]) -> String {
    let (mut out, mut buf, mut bits) = (String::new(), 0u32, 0);
    for b in data {
        buf = (buf << 8) | *b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(B32[((buf >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(B32[((buf << (5 - bits)) & 31) as usize] as char);
    }
    out
}

pub fn new_totp_secret() -> [u8; 20] {
    let mut s = [0u8; 20];
    rand::rngs::OsRng.fill_bytes(&mut s);
    s
}

fn totp_at(secret: &[u8], step: i64) -> u32 {
    let mut m = <Hmac<sha1::Sha1> as Mac>::new_from_slice(secret).expect("hmac");
    m.update(&step.to_be_bytes());
    let h = m.finalize().into_bytes();
    let o = (h[19] & 15) as usize;
    (u32::from_be_bytes([h[o], h[o + 1], h[o + 2], h[o + 3]]) & 0x7fff_ffff) % 1_000_000
}

/// Trả về bước thời gian khớp nếu mã đúng (lệch tối đa ±30 giây) và chưa dùng.
pub fn verify_totp(secret: &[u8], code: &str, now: i64, last_step: i64) -> Option<i64> {
    let code: u32 = code.trim().parse().ok()?;
    let cur = now / 30;
    (cur - 1..=cur + 1).find(|s| *s > last_step && totp_at(secret, *s) == code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_roundtrip_and_tamper() {
        let s = Sealer::new(&"ab".repeat(32)).unwrap();
        let mut c = s.seal(b"secret");
        assert_eq!(s.open(&c).unwrap(), b"secret");
        *c.last_mut().unwrap() ^= 1;
        assert!(s.open(&c).is_err());
        assert!(Sealer::new("abcd").is_err());
    }

    #[test]
    fn totp_rfc6238_vector() {
        // RFC 6238: T=59 giây, mã 8 số 94287082, lấy 6 số cuối.
        let secret = b"12345678901234567890";
        assert_eq!(verify_totp(secret, "287082", 59, 0), Some(1));
        assert_eq!(verify_totp(secret, "287082", 59, 1), None, "không dùng lại mã");
        assert_eq!(verify_totp(secret, "287083", 59, 0), None);
        assert_eq!(base32(b"foobar"), "MZXW6YTBOI");
    }

    #[test]
    fn password_hash() {
        let h = hash_password("mat-khau-1").unwrap();
        assert!(verify_password("mat-khau-1", &h));
        assert!(!verify_password("khac", &h));
    }
}
