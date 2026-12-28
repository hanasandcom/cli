use anyhow::{ensure, Result};
use std::{fs, io, path::Path};
use windows_sys::Win32::Security::Credentials::*;

fn target(id: uuid::Uuid) -> Vec<u16> {
    format!("Hanasand CLI/{id}\0").encode_utf16().collect()
}
pub fn put(bytes: &mut [u8]) -> Result<uuid::Uuid> {
    let id = uuid::Uuid::new_v4();
    let mut name = target(id);
    let entry = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        TargetName: name.as_mut_ptr(),
        CredentialBlob: bytes.as_mut_ptr(),
        CredentialBlobSize: bytes.len().try_into()?,
        ..Default::default()
    };
    if unsafe { CredWriteW(&entry, 0) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(id)
}
pub fn get(bytes: Vec<u8>) -> Result<Vec<u8>> {
    let Ok(id) = serde_json::from_slice::<String>(&bytes) else {
        return Ok(bytes);
    };
    let name = target(id.parse()?);
    let mut raw = std::ptr::null_mut();
    if unsafe { CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut raw) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    ensure!(!raw.is_null(), "Missing credential");
    unsafe {
        let entry = &*raw;
        let data = if entry.CredentialBlobSize > 0 && !entry.CredentialBlob.is_null() {
            std::slice::from_raw_parts(entry.CredentialBlob, entry.CredentialBlobSize as usize)
                .to_vec()
        } else {
            vec![]
        };
        CredFree(raw.cast());
        Ok(data)
    }
}
pub fn previous(path: &Path) -> Option<uuid::Uuid> {
    serde_json::from_slice::<String>(&fs::read(path).ok()?)
        .ok()?
        .parse()
        .ok()
}
pub fn forget(old: Option<uuid::Uuid>) {
    if let Some(id) = old {
        unsafe {
            CredDeleteW(target(id).as_ptr(), CRED_TYPE_GENERIC, 0);
        }
    }
}
