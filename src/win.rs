use crate::{Res, wide};
use std::ptr;
use windows::{
    Win32::{
        Foundation::*, Security::Credentials::*, System::Registry::*, UI::WindowsAndMessaging::*,
    },
    core::{HRESULT, PCWSTR, PWSTR, w},
};
use zeroize::{Zeroize, Zeroizing};

pub fn credential_exists(target: &str) -> Res<bool> {
    let t = wide(target);
    let mut c = ptr::null_mut();
    unsafe {
        match CredReadW(PCWSTR(t.as_ptr()), CRED_TYPE_GENERIC, None, &mut c) {
            Ok(()) => {
                let size = (*c).CredentialBlobSize as usize;
                if size > 0 && !(*c).CredentialBlob.is_null() {
                    std::slice::from_raw_parts_mut((*c).CredentialBlob, size).zeroize();
                }
                CredFree(c.cast());
                Ok(true)
            }
            Err(e) if e.code() == HRESULT::from_win32(ERROR_NOT_FOUND.0) => Ok(false),
            Err(_) => Err("credential_read_failed"),
        }
    }
}
pub fn env_exists(name: &str) -> Res<bool> {
    let n = wide(name);
    let mut size = 0;
    match unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Environment"),
            PCWSTR(n.as_ptr()),
            RRF_RT_ANY | RRF_NOEXPAND,
            None,
            None,
            Some(&mut size),
        )
    } {
        ERROR_SUCCESS => Ok(true),
        ERROR_FILE_NOT_FOUND => Ok(false),
        _ => Err("registry_read_failed"),
    }
}

pub fn save(name: &str, target: &str, env: bool, value: &str) -> Res<()> {
    let mut secret = Zeroizing::new(wide(value));
    let count = secret.len() - 1;
    if !env {
        if count * 2 > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
            return Err("value_too_long");
        }
        let mut t = wide(target);
        let mut user = wide(name);
        let cred = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(t.as_mut_ptr()),
            UserName: PWSTR(user.as_mut_ptr()),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            CredentialBlobSize: (count * 2) as u32,
            CredentialBlob: secret.as_mut_ptr().cast(),
            ..Default::default()
        };
        unsafe { CredWriteW(&cred, 0) }.map_err(|_| "credential_write_failed")
    } else {
        let n = wide(name);
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                w!("Environment"),
                PCWSTR(n.as_ptr()),
                REG_SZ.0,
                Some(secret.as_ptr().cast()),
                secret.len() as u32 * 2,
            )
            .ok()
            .map_err(|_| "registry_write_failed")?;
            let _ = SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(w!("Environment").as_ptr() as isize),
                SMTO_ABORTIFHUNG,
                200,
                None,
            );
        }
        Ok(())
    }
}

pub fn desktop() -> bool {
    use windows::Win32::System::StationsAndDesktops::*;
    unsafe {
        let Ok(station) = GetProcessWindowStation() else {
            return false;
        };
        let mut flags = USEROBJECTFLAGS::default();
        GetUserObjectInformationW(
            HANDLE(station.0),
            UOI_FLAGS,
            Some((&mut flags as *mut USEROBJECTFLAGS).cast()),
            std::mem::size_of_val(&flags) as u32,
            None,
        )
        .is_ok()
            && flags.dwFlags & 1 != 0
    }
}
