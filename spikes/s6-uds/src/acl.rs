//! Owner-only DACLs for `%LOCALAPPDATA%\zookeepr\run` and the socket file, plus a checker that parses the SDDL back.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW, ConvertStringSidToSidW, GetNamedSecurityInfoW,
    SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
};
use windows_sys::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, EqualSid, GetSecurityDescriptorDacl, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}

fn last() -> io::Error {
    io::Error::last_os_error()
}

unsafe fn take_wide(p: *mut u16) -> String {
    let mut n = 0;
    while unsafe { *p.add(n) } != 0 {
        n += 1;
    }
    let s = OsString::from_wide(unsafe { std::slice::from_raw_parts(p, n) });
    unsafe { LocalFree(p.cast()) };
    s.to_string_lossy().into_owned()
}

/// String form (`S-1-5-21-…`) of the SID in this process's token.
pub fn current_user_sid() -> io::Result<String> {
    unsafe {
        let mut tok: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 {
            return Err(last());
        }
        let mut len = 0u32;
        windows_sys::Win32::Security::GetTokenInformation(tok, TokenUser, null_mut(), 0, &mut len);
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        let ok = windows_sys::Win32::Security::GetTokenInformation(
            tok,
            TokenUser,
            buf.as_mut_ptr().cast(),
            len,
            &mut len,
        );
        if ok == 0 {
            let e = last();
            CloseHandle(tok);
            return Err(e);
        }
        let tu = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s: *mut u16 = null_mut();
        let ok = ConvertSidToStringSidW(tu.User.Sid, &mut s);
        CloseHandle(tok);
        if ok == 0 {
            return Err(last());
        }
        Ok(take_wide(s))
    }
}

/// `O:<sid>D:P(A;OICI;FA;;;<sid>)`: protected (no inheritance from the parent), the only ACE is full control for us.
pub fn owner_only_dir_sddl(sid: &str) -> String {
    format!("O:{sid}D:P(A;OICI;FA;;;{sid})")
}

/// Control directory: us plus SYSTEM, Administrators and all local Users get full control.
pub fn open_dir_sddl(sid: &str) -> String {
    format!("O:{sid}D:P(A;OICI;FA;;;{sid})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;BU)")
}

/// Explicit, protected, owner-only DACL for a single file (the socket).
pub fn owner_only_file_sddl(sid: &str) -> String {
    format!("D:P(A;;FA;;;{sid})")
}

struct Sd(*mut core::ffi::c_void);
impl Drop for Sd {
    fn drop(&mut self) {
        unsafe { LocalFree(self.0) };
    }
}

fn parse_sddl(sddl: &str) -> io::Result<Sd> {
    let w = wide(OsStr::new(sddl));
    let mut psd = null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(w.as_ptr(), SDDL_REVISION_1, &mut psd, null_mut())
    } == 0
    {
        return Err(last());
    }
    Ok(Sd(psd))
}

/// Create `dir` (the parent must exist) with the given SDDL applied atomically at creation. An existing dir gets the
/// DACL replaced.
pub fn create_dir_with_sddl(dir: &Path, sddl: &str) -> io::Result<()> {
    let sd = parse_sddl(sddl)?;
    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: 0,
    };
    let w = wide(dir.as_os_str());
    if unsafe { CreateDirectoryW(w.as_ptr(), &sa) } != 0 {
        return Ok(());
    }
    let e = last();
    if e.raw_os_error() == Some(183) {
        // ERROR_ALREADY_EXISTS
        return set_protected_dacl(dir, sddl);
    }
    Err(e)
}

/// Replace the DACL of an existing object with the DACL of `sddl`, marked protected.
pub fn set_protected_dacl(path: &Path, sddl: &str) -> io::Result<()> {
    let sd = parse_sddl(sddl)?;
    let mut present = 0;
    let mut defaulted = 0;
    let mut dacl: *mut ACL = null_mut();
    if unsafe { GetSecurityDescriptorDacl(sd.0, &mut present, &mut dacl, &mut defaulted) } == 0 {
        return Err(last());
    }
    let mut w = wide(path.as_os_str());
    let rc = unsafe {
        SetNamedSecurityInfoW(
            w.as_mut_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            dacl,
            null(),
        )
    };
    if rc != 0 {
        return Err(io::Error::from_raw_os_error(rc as i32));
    }
    Ok(())
}

/// Owner + DACL of `path` as an SDDL string, e.g. `O:S-1-5-…D:PAI(A;OICIID;FA;;;S-1-5-…)`.
pub fn sddl_of(path: &Path) -> io::Result<String> {
    let mut w = wide(path.as_os_str());
    let mut psd = null_mut();
    let rc = unsafe {
        GetNamedSecurityInfoW(
            w.as_mut_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            &mut psd,
        )
    };
    if rc != 0 {
        return Err(io::Error::from_raw_os_error(rc as i32));
    }
    let _guard = Sd(psd);
    let mut s: *mut u16 = null_mut();
    if unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            psd,
            SDDL_REVISION_1,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut s,
            null_mut(),
        )
    } == 0
    {
        return Err(last());
    }
    Ok(unsafe { take_wide(s) })
}

/// SDDL prints some SIDs as aliases (the built-in Administrator, RID 500, comes back as `LA`), so compare the SIDs
/// themselves, not the strings.
fn sid_eq(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    unsafe {
        let (wa, wb) = (wide(OsStr::new(a)), wide(OsStr::new(b)));
        let (mut pa, mut pb) = (null_mut(), null_mut());
        let mut eq = false;
        if ConvertStringSidToSidW(wa.as_ptr(), &mut pa) != 0 {
            if ConvertStringSidToSidW(wb.as_ptr(), &mut pb) != 0 {
                eq = EqualSid(pa, pb) != 0;
                LocalFree(pb);
            }
            LocalFree(pa);
        }
        eq
    }
}

/// Verdict on an SDDL: the DACL has at least one ACE and every ACE is an Allow for `sid` alone.
/// `need_protected` additionally demands the `P` (no inheritance) flag, which a directory we created must carry.
pub fn verify_owner_only(sddl: &str, sid: &str, need_protected: bool) -> Result<(), String> {
    let d = sddl.find("D:").ok_or("no DACL in SDDL")?;
    let dacl = &sddl[d + 2..];
    let first_paren = dacl.find('(').ok_or("DACL has no ACEs (denies everyone)")?;
    let flags = &dacl[..first_paren];
    if need_protected && !flags.contains('P') {
        return Err(format!("DACL is not protected (flags `{flags}`)"));
    }
    let mut n = 0;
    for ace in dacl[first_paren..].split('(').filter(|s| !s.is_empty()) {
        let ace = ace.trim_end_matches(')');
        let f: Vec<&str> = ace.split(';').collect();
        if f.len() < 6 {
            return Err(format!("unparsable ACE `{ace}`"));
        }
        if f[0] != "A" {
            return Err(format!("ACE `{ace}` is not a plain Allow"));
        }
        if !sid_eq(f[5], sid) {
            return Err(format!("ACE `{ace}` grants a principal other than {sid}"));
        }
        n += 1;
    }
    if n == 0 {
        return Err("DACL has no ACEs".into());
    }
    Ok(())
}
