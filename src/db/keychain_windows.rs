//! Windows' own password store (Credential Manager): what is kept there is encrypted for the
//! signed-in user.

use crate::system::windows::wide;
use std::ffi::OsStr;
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::Security::Credentials::{CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW};

/// An entry holds this much; a longer secret (a token, a key) goes on in the next one.
const ROOM: usize = CRED_MAX_CREDENTIAL_BLOB_SIZE as usize;

fn name(service: &str, id: &str, part: usize) -> Vec<u16> {
    let more = if part == 0 { String::new() } else { format!("#{part}") };
    wide(OsStr::new(&format!("{service}/{id}{more}")))
}

fn read_part(service: &str, id: &str, part: usize) -> Option<Vec<u8>> {
    unsafe {
        let mut found: *mut CREDENTIALW = std::ptr::null_mut();
        if CredReadW(name(service, id, part).as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) == 0 {
            return None;
        }
        let (at, len) = ((*found).CredentialBlob, (*found).CredentialBlobSize as usize);
        let bytes = if at.is_null() { Vec::new() } else { std::slice::from_raw_parts(at, len).to_vec() };
        CredFree(found.cast());
        Some(bytes)
    }
}

/// Deletes the entries from `part` on.
fn delete_from(service: &str, id: &str, part: usize) {
    for n in part.. {
        if unsafe { CredDeleteW(name(service, id, n).as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
            break;
        }
    }
}

pub fn read(service: &str, id: &str) -> Option<String> {
    let mut all = read_part(service, id, 0)?;
    let mut part = 1;
    // Only a full entry goes on.
    while all.len() == part * ROOM {
        let Some(more) = read_part(service, id, part) else { break };
        all.extend(more);
        part += 1;
    }
    String::from_utf8(all).ok()
}

pub fn write(service: &str, id: &str, secret: &str) -> Result<(), String> {
    let user = wide(OsStr::new(id));
    let bytes = secret.as_bytes();
    let parts = bytes.len().div_ceil(ROOM).max(1);
    for part in 0..parts {
        let piece = &bytes[part * ROOM..bytes.len().min((part + 1) * ROOM)];
        let mut target = name(service, id, part);
        let entry = CREDENTIALW {
            Flags: 0,
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            Comment: std::ptr::null_mut(),
            LastWritten: FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 },
            CredentialBlobSize: piece.len() as u32,
            CredentialBlob: piece.as_ptr().cast_mut(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            AttributeCount: 0,
            Attributes: std::ptr::null_mut(),
            TargetAlias: std::ptr::null_mut(),
            UserName: user.as_ptr().cast_mut(),
        };
        if unsafe { CredWriteW(&entry, 0) } == 0 {
            return Err(format!("Couldn't save in Windows' Credential Manager: {}", std::io::Error::last_os_error()));
        }
    }
    delete_from(service, id, parts);
    Ok(())
}

pub fn delete(service: &str, id: &str) {
    delete_from(service, id, 0);
}

#[cfg(test)]
mod tests {
    /// The real store (OSKL_DB_LIVE=1): written, replaced, read back, deleted.
    #[test]
    fn the_store_round_trip() {
        if std::env::var_os("OSKL_DB_LIVE").is_none() {
            return;
        }
        let (svc, id) = ("OSKL Code test", "round-trip");
        let long = "0123456789".repeat(700);
        for secret in ["first", "p@ss \"q\" ✓", "", &long, "short again"] {
            super::write(svc, id, secret).unwrap();
            assert_eq!(super::read(svc, id).as_deref(), Some(secret));
        }
        super::delete(svc, id);
        assert_eq!(super::read(svc, id), None);
    }
}
