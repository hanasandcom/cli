// Native keys add a stable lease alias. Only independently attested keys
// qualify for reserved capacity.
pub(super) fn proof(token: &str) -> Option<serde_json::Value> {
    let message = format!("hanasand-guest-native-v1\n{token}");
    let (point, signature) = sign(message.as_bytes())?;
    let alg = if cfg!(target_os = "macos") {
        &ring::signature::ECDSA_P256_SHA256_ASN1
    } else {
        &ring::signature::ECDSA_P256_SHA256_FIXED
    };
    ring::signature::UnparsedPublicKey::new(alg, point)
        .verify(message.as_bytes(), &signature)
        .ok()?;
    Some(
        serde_json::json!({"point":super::hex(&point),"signature":super::hex(&signature),
        "der":cfg!(target_os="macos")}),
    )
}

#[cfg(target_os = "macos")]
fn sign(message: &[u8]) -> Option<([u8; 65], Vec<u8>)> {
    unsafe extern "C" {
        fn guest_sign(message: *const u8, len: usize, point: *mut u8, sig: *mut u8) -> i32;
    }
    let mut point = [0; 65];
    let mut sig = [0; 72];
    // SAFETY: guest_sign checks both output sizes and retains no pointers.
    let len = unsafe {
        guest_sign(
            message.as_ptr(),
            message.len(),
            point.as_mut_ptr(),
            sig.as_mut_ptr(),
        )
    };
    (1..=72)
        .contains(&len)
        .then(|| (point, sig[..len as usize].to_vec()))
}

#[cfg(windows)]
fn sign(message: &[u8]) -> Option<([u8; 65], Vec<u8>)> {
    use std::ptr::null;
    use windows_sys::Win32::Security::Cryptography::*;
    struct Handle(usize);
    impl Drop for Handle {
        fn drop(&mut self) {
            if self.0 != 0 {
                unsafe {
                    NCryptFreeObject(self.0);
                }
            }
        }
    }
    let mut provider = Handle(0);
    let mut key = Handle(0);
    let name = windows_sys::w!("HanasandGuestV1");
    let flags = NCRYPT_SILENT_FLAG;
    let hash = ring::digest::digest(&ring::digest::SHA256, message);
    let mut blob = [0u8; 72];
    let mut sig = vec![0u8; 64];
    let mut n = 0;
    // SAFETY: handles are owned until return, all output lengths match buffers.
    unsafe {
        if NCryptOpenStorageProvider(&mut provider.0, MS_PLATFORM_CRYPTO_PROVIDER, 0) != 0 {
            return None;
        }
        if NCryptOpenKey(provider.0, &mut key.0, name, 0, flags) != 0
            && (NCryptCreatePersistedKey(
                provider.0,
                &mut key.0,
                NCRYPT_ECDSA_P256_ALGORITHM,
                name,
                0,
                0,
            ) != 0
                || NCryptFinalizeKey(key.0, flags) != 0)
        {
            return None;
        }
        if NCryptExportKey(
            key.0,
            0,
            BCRYPT_ECCPUBLIC_BLOB,
            null(),
            blob.as_mut_ptr(),
            72,
            &mut n,
            flags,
        ) != 0
            || n != 72
        {
            return None;
        }
        if NCryptSignHash(
            key.0,
            null(),
            hash.as_ref().as_ptr(),
            32,
            sig.as_mut_ptr(),
            64,
            &mut n,
            flags,
        ) != 0
            || n != 64
        {
            return None;
        }
    }
    let mut point = [4; 65];
    point[1..].copy_from_slice(&blob[8..]);
    Some((point, sig))
}

#[cfg(target_os = "linux")]
fn sign(message: &[u8]) -> Option<([u8; 65], Vec<u8>)> {
    use purecrypto_tpm::{
        transport::DeviceTransport,
        types::{
            constants::{pt, rh, Alg},
            handles::Handle,
            signature::{SigScheme, Signature, Ticket},
            structures::{Buffer, Public, PublicId, SensitiveCreate},
        },
        Auth, Tpm,
    };
    let mut tpm = Tpm::new(DeviceTransport::open_default().ok()?);
    // Skip managed owner hierarchies. Never attempt a password on them.
    if tpm.get_tpm_property(pt::PERMANENT).ok()?? & 1 != 0 {
        return None;
    }
    let mut template = Public::ecc_signing(Alg::SHA256);
    template.unique = PublicId::Ecc {
        x: Buffer(b"com.hanasand.cli.guest.v1".to_vec()),
        y: Buffer::empty(),
    };
    let mut auth = Auth::Password(b"");
    let key = tpm
        .create_primary(
            Handle(rh::OWNER),
            &SensitiveCreate::default(),
            &template,
            &mut auth,
        )
        .ok()?;
    let hash = ring::digest::digest(&ring::digest::SHA256, message);
    let result = tpm.sign(
        key.handle,
        key.name.as_slice(),
        hash.as_ref(),
        &SigScheme::Ecdsa { hash: Alg::SHA256 },
        &Ticket::null_hashcheck(),
        &mut auth,
    );
    let _ = tpm.flush_context(key.handle);
    let Signature::Ecdsa { r, s, .. } = result.ok()? else {
        return None;
    };
    let public = key.public_area().ok()?;
    let ecc = public.ecc_public_key()?;
    fn pair(a: &[u8], b: &[u8]) -> Option<[u8; 64]> {
        if a.len() > 32 || b.len() > 32 {
            return None;
        }
        let mut buf = [0; 64];
        buf[32 - a.len()..32].copy_from_slice(a);
        buf[64 - b.len()..].copy_from_slice(b);
        Some(buf)
    }
    let mut point = [4; 65];
    point[1..].copy_from_slice(&pair(ecc.x, ecc.y)?);
    Some((point, pair(r.as_slice(), s.as_slice())?.to_vec()))
}
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn sign(_: &[u8]) -> Option<([u8; 65], Vec<u8>)> {
    None
}

#[cfg(test)]
#[test]
#[ignore = "requires a supported native hardware provider"]
fn native_key_is_stable() {
    let a = proof("one").expect("native signing unavailable");
    let b = proof("two").expect("second signature unavailable");
    assert_eq!(a["point"], b["point"]);
    assert_ne!(a["signature"], b["signature"]);
}
