//! The work under `crypto.subtle`: digests, HMAC, PBKDF2 and signature checks, all from `ring`.
//! `platform.js` holds the keys and the Web Crypto rules; only it holds this native, so a page
//! cannot ask. Random bytes are not here: they come from the run's seed, in the script itself.
//!
//! Signing with a private key, encryption and key agreement are not offered
//! (`docs/techdebt/webcrypto-limits.md`).

use std::num::NonZeroU32;

use boa_engine::object::builtins::JsArrayBuffer;
use boa_engine::{Context, JsNativeError, JsResult, JsValue};
use ring::{digest, hmac, pbkdf2, signature};

use crate::STATE;

/// The most bytes one call may hand over.
const MAX_INPUT: usize = 16 * 1024 * 1024;
/// The most PBKDF2 work one call may ask for, in rounds times blocks of output.
const MAX_ROUNDS: u64 = 2_000_000;
/// The most work one page may ask for in all, counted in bytes hashed. This is native code, which
/// the loop limit does not see. A few seconds on an ordinary machine.
const MAX_WORK: u64 = 1 << 30;
/// What one derivation round and one signature check count as.
const ROUND: u64 = 256;
const SIGNATURE: u64 = 1 << 18;

fn fail(message: &str) -> boa_engine::JsError {
    JsNativeError::typ().with_message(message.to_owned()).into()
}

/// Count work about to be done, and refuse it once the page has had its share.
fn charge(work: u64) -> JsResult<()> {
    STATE.with(|s| {
        let mut state = s.borrow_mut();
        let state = state.as_mut().ok_or_else(|| fail("no page"))?;
        state.hashed = state.hashed.saturating_add(work.max(1024));
        if state.hashed > MAX_WORK {
            return Err(fail("this page has asked for too much cryptography"));
        }
        Ok(())
    })
}

fn text(args: &[JsValue], i: usize) -> String {
    args.get(i)
        .and_then(JsValue::as_string)
        .map(|s| s.to_std_string_escaped())
        .unwrap_or_default()
}

fn bytes(args: &[JsValue], i: usize) -> JsResult<Vec<u8>> {
    let object = args
        .get(i)
        .and_then(JsValue::as_object)
        .ok_or_else(|| fail("expected bytes"))?;
    let buffer = JsArrayBuffer::from_object(object)?;
    if buffer.byte_length() > MAX_INPUT {
        return Err(fail("more than 16 MB at once"));
    }
    buffer
        .to_vec()
        .ok_or_else(|| fail("the buffer is detached"))
}

fn buffer(out: &[u8], ctx: &mut Context) -> JsResult<JsValue> {
    let made = JsArrayBuffer::new(out.len(), ctx)?;
    if let Some(mut data) = made.data_mut() {
        data.copy_from_slice(out);
    }
    Ok(made.into())
}

fn hmac_of(hash: &str) -> JsResult<hmac::Algorithm> {
    match hash {
        "SHA-1" => Ok(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY),
        "SHA-256" => Ok(hmac::HMAC_SHA256),
        "SHA-384" => Ok(hmac::HMAC_SHA384),
        "SHA-512" => Ok(hmac::HMAC_SHA512),
        _ => Err(fail("no such hash")),
    }
}

fn pbkdf2_of(hash: &str) -> JsResult<(pbkdf2::Algorithm, usize)> {
    match hash {
        "SHA-1" => Ok((pbkdf2::PBKDF2_HMAC_SHA1, 20)),
        "SHA-256" => Ok((pbkdf2::PBKDF2_HMAC_SHA256, 32)),
        "SHA-384" => Ok((pbkdf2::PBKDF2_HMAC_SHA384, 48)),
        "SHA-512" => Ok((pbkdf2::PBKDF2_HMAC_SHA512, 64)),
        _ => Err(fail("no such hash")),
    }
}

fn rsa_of(scheme: &str) -> JsResult<&'static signature::RsaParameters> {
    match scheme {
        "PKCS1 SHA-256" => Ok(&signature::RSA_PKCS1_2048_8192_SHA256),
        "PKCS1 SHA-384" => Ok(&signature::RSA_PKCS1_2048_8192_SHA384),
        "PKCS1 SHA-512" => Ok(&signature::RSA_PKCS1_2048_8192_SHA512),
        "PSS SHA-256" => Ok(&signature::RSA_PSS_2048_8192_SHA256),
        "PSS SHA-384" => Ok(&signature::RSA_PSS_2048_8192_SHA384),
        "PSS SHA-512" => Ok(&signature::RSA_PSS_2048_8192_SHA512),
        _ => Err(fail("no such signature scheme")),
    }
}

/// `args` are `"webcrypto"`, the operation, and what it works on.
pub(crate) fn op(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (what, how) = (text(args, 1), text(args, 2));
    match what.as_str() {
        "digest" => {
            let algorithm = match how.as_str() {
                "SHA-1" => &digest::SHA1_FOR_LEGACY_USE_ONLY,
                "SHA-256" => &digest::SHA256,
                "SHA-384" => &digest::SHA384,
                "SHA-512" => &digest::SHA512,
                _ => return Err(fail("no such hash")),
            };
            let data = bytes(args, 3)?;
            charge(data.len() as u64)?;
            buffer(digest::digest(algorithm, &data).as_ref(), ctx)
        }
        "sign" => {
            let (key, data) = (bytes(args, 3)?, bytes(args, 4)?);
            charge((key.len() + data.len()) as u64)?;
            let key = hmac::Key::new(hmac_of(&how)?, &key);
            buffer(hmac::sign(&key, &data).as_ref(), ctx)
        }
        "verify" => {
            let (key, data) = (bytes(args, 3)?, bytes(args, 4)?);
            charge((key.len() + data.len()) as u64)?;
            let key = hmac::Key::new(hmac_of(&how)?, &key);
            Ok(hmac::verify(&key, &data, &bytes(args, 5)?).is_ok().into())
        }
        "pbkdf2" => {
            let (algorithm, block) = pbkdf2_of(&how)?;
            let (password, salt) = (bytes(args, 3)?, bytes(args, 4)?);
            let rounds = args.get(5).and_then(JsValue::as_number).unwrap_or(0.0);
            let length = args.get(6).and_then(JsValue::as_number).unwrap_or(0.0);
            // Both casts saturate, and the bound below holds for what they make.
            let (rounds, length) = (rounds as u64, length as usize);
            let blocks = length.div_ceil(block).max(1) as u64;
            if length > 1024 || rounds.saturating_mul(blocks) > MAX_ROUNDS {
                return Err(fail("too much key derivation for one call"));
            }
            let rounds = u32::try_from(rounds)
                .ok()
                .and_then(NonZeroU32::new)
                .ok_or_else(|| fail("iterations must be at least 1"))?;
            // The salt is hashed again for every block of output.
            let each = u64::from(rounds.get()) * ROUND + (password.len() + salt.len()) as u64;
            charge(blocks.saturating_mul(each))?;
            let mut out = vec![0; length];
            pbkdf2::derive(algorithm, rounds, &salt, &password, &mut out);
            buffer(&out, ctx)
        }
        "rsa" => {
            let (n, e) = (bytes(args, 3)?, bytes(args, 4)?);
            let (sig, data) = (bytes(args, 5)?, bytes(args, 6)?);
            charge(SIGNATURE + data.len() as u64)?;
            let key = signature::RsaPublicKeyComponents { n, e };
            Ok(key.verify(rsa_of(&how)?, &data, &sig).is_ok().into())
        }
        "ecdsa" => {
            let algorithm: &dyn signature::VerificationAlgorithm = match how.as_str() {
                "P-256 SHA-256" => &signature::ECDSA_P256_SHA256_FIXED,
                "P-384 SHA-384" => &signature::ECDSA_P384_SHA384_FIXED,
                _ => return Err(fail("that curve and hash are not offered")),
            };
            let point = bytes(args, 3)?;
            let (sig, data) = (bytes(args, 4)?, bytes(args, 5)?);
            charge(SIGNATURE + data.len() as u64)?;
            let key = signature::UnparsedPublicKey::new(algorithm, point);
            Ok(key.verify(&data, &sig).is_ok().into())
        }
        _ => Err(fail("no such operation")),
    }
}
