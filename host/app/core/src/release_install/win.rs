//! The Windows side of [`super`]: the folder, the held file, `WinVerifyTrust` and `msiexec`.
//! It must run elevated (the folder is for SYSTEM and Administrators only). Tested on `ci-win`
//! (owed; the R2.29 test plan), compile-checked from Linux with `scripts/check-windows.sh`.
//!
//! Every API, structure and constant, with Microsoft's page (read 2026-11-30 unless marked):
//!
//! - `SHGetKnownFolderPath`, `FOLDERID_ProgramFiles` (read 2026-12-03; [`UPDATES_DIR`]'s
//!   parent, `%ProgramFiles%`):
//!   <https://learn.microsoft.com/en-us/windows/win32/api/shlobj_core/nf-shlobj_core-shgetknownfolderpath>,
//!   <https://learn.microsoft.com/en-us/windows/win32/shell/knownfolderid>; the string is freed
//!   with `CoTaskMemFree`:
//!   <https://learn.microsoft.com/en-us/windows/win32/api/combaseapi/nf-combaseapi-cotaskmemfree>.
//! - The folder's access list, [`FOLDER_SDDL`]: `D:` a DACL, `P` protected (no inherited
//!   entries), `(A;OICI;FA;;;SY)` allow, inherited by files and folders, all file access, to
//!   Local System; the same for `BA`, built-in Administrators. Format:
//!   <https://learn.microsoft.com/en-us/windows/win32/secauthz/security-descriptor-string-format>,
//!   <https://learn.microsoft.com/en-us/windows/win32/secauthz/ace-strings>,
//!   <https://learn.microsoft.com/en-us/windows/win32/secauthz/sid-strings>. Converted with
//!   `ConvertStringSecurityDescriptorToSecurityDescriptorW` (`SDDL_REVISION_1`; freed with
//!   `LocalFree`):
//!   <https://learn.microsoft.com/en-us/windows/win32/api/sddl/nf-sddl-convertstringsecuritydescriptortosecuritydescriptorw>,
//!   <https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-localfree>;
//!   given to `CreateDirectoryW` (fails with `ERROR_ALREADY_EXISTS` when the name is taken):
//!   <https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createdirectoryw>.
//! - Share modes, `CREATE_NEW` (std's `create_new`), `FILE_FLAG_BACKUP_SEMANTICS` (needed to
//!   open a folder) and `FILE_FLAG_OPEN_REPARSE_POINT`: `CreateFileW`,
//!   <https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createfilew>
//!   (std's `OpenOptionsExt::share_mode` and `custom_flags` pass them through). A handle opened
//!   without `FILE_SHARE_WRITE` and `FILE_SHARE_DELETE` makes every later open for write or
//!   delete fail (that page, `dwShareMode`). Renaming needs delete access: ASSUMED (tested on
//!   `ci-win`, test W4).
//! - File attributes: `GetFileInformationByHandle`, `BY_HANDLE_FILE_INFORMATION`:
//!   <https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-getfileinformationbyhandle>,
//!   <https://learn.microsoft.com/en-us/windows/win32/api/fileapi/ns-fileapi-by_handle_file_information>.
//!   Its 64-bit file index "is not guaranteed to be unique on ReFS" (that page), so the file's
//!   identity is the 128-bit id from `GetFileInformationByHandleEx` with `FileIdInfo`
//!   (`FILE_ID_INFO`: volume serial number + 128-bit id "uniquely identify a file on a single
//!   computer"):
//!   <https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-getfileinformationbyhandleex>,
//!   <https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_id_info>
//!   (read 2026-11-30). That page lists no minimum client version (server: 2012): that it works
//!   on Windows 10 and 11 is ASSUMED (ci-win test W1 checks it). When it fails, the 64-bit index
//!   is used instead; only an administrator could swap the file anyway (the folder's access list).
//! - `WinVerifyTrust` with `WINTRUST_ACTION_GENERIC_VERIFY_V2` (the Authenticode policy),
//!   `hwnd` = `INVALID_HANDLE_VALUE` (no interactive user), trusted only when it returns 0:
//!   <https://learn.microsoft.com/en-us/windows/win32/api/wintrust/nf-wintrust-winverifytrust>.
//!   `WINTRUST_DATA` (`WTD_UI_NONE`, `WTD_REVOKE_WHOLECHAIN`, `WTD_CHOICE_FILE`,
//!   `WTD_STATEACTION_VERIFY` then `WTD_STATEACTION_CLOSE`,
//!   `WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT`):
//!   <https://learn.microsoft.com/en-us/windows/win32/api/wintrust/ns-wintrust-wintrust_data>.
//!   `WINTRUST_FILE_INFO` (`hFile` optional, "a handle to the open file to be verified", the
//!   path required):
//!   <https://learn.microsoft.com/en-us/windows/win32/api/wintrust/ns-wintrust-wintrust_file_info>.
//!   For an MSI the subject interface package may open the package again by its path, as
//!   structured storage, instead of reading through `hFile` (ASSUMED either way; ci-win test W5
//!   shows that open works beside the held handle, which shares read only). It is the same file
//!   either way: while the handle is held nobody can write, rename or replace it.
//! - The signer: `WTHelperProvDataFromStateData`, `WTHelperGetProvSignerFromChain`,
//!   `CRYPT_PROVIDER_SGNR.pChainContext`:
//!   <https://learn.microsoft.com/en-us/windows/win32/api/wintrust/nf-wintrust-wthelperprovdatafromstatedata>,
//!   <https://learn.microsoft.com/en-us/windows/win32/api/wintrust/nf-wintrust-wthelpergetprovsignerfromchain>,
//!   <https://learn.microsoft.com/en-us/windows/win32/api/wintrust/ns-wintrust-crypt_provider_sgnr>;
//!   the leaf is element 0 of simple chain 0:
//!   <https://learn.microsoft.com/en-us/windows/win32/api/wincrypt/ns-wincrypt-cert_chain_context>,
//!   <https://learn.microsoft.com/en-us/windows/win32/api/wincrypt/ns-wincrypt-cert_simple_chain>,
//!   <https://learn.microsoft.com/en-us/windows/win32/api/wincrypt/ns-wincrypt-cert_chain_element>.
//! - Its EKUs, from the extension only (`CERT_FIND_EXT_ONLY_ENHKEY_USAGE_FLAG`; `CTL_USAGE`):
//!   <https://learn.microsoft.com/en-us/windows/win32/api/wincrypt/nf-wincrypt-certgetenhancedkeyusage>.
//!   Its organization (`CERT_NAME_ATTR_TYPE` with `szOID_ORGANIZATION_NAME`, "2.5.4.10"):
//!   <https://learn.microsoft.com/en-us/windows/win32/api/wincrypt/nf-wincrypt-certgetnamestringw>.
//! - `msiexec.exe` from `GetSystemDirectoryW` (`crate::platform::windows::system_dir`):
//!   <https://learn.microsoft.com/en-us/windows/win32/api/sysinfoapi/nf-sysinfoapi-getsystemdirectoryw>.

use super::{msiexec_args, Platform, SignerInfo};
use ::windows::core::{HSTRING, PCWSTR};
use ::windows::Win32::Foundation::{
    LocalFree, ERROR_ALREADY_EXISTS, HANDLE, HLOCAL, HWND, INVALID_HANDLE_VALUE,
};
use ::windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use ::windows::Win32::Security::Cryptography::{
    szOID_ORGANIZATION_NAME, CertGetEnhancedKeyUsage, CertGetNameStringW, CERT_CONTEXT,
    CERT_FIND_EXT_ONLY_ENHKEY_USAGE_FLAG, CERT_NAME_ATTR_TYPE, CTL_USAGE,
};
use ::windows::Win32::Security::WinTrust::{
    WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust,
    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
    WTD_CHOICE_FILE, WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT, WTD_REVOKE_WHOLECHAIN,
    WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
};
use ::windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use ::windows::Win32::Storage::FileSystem::{
    CreateDirectoryW, FileIdInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_SHARE_READ,
    FILE_SHARE_WRITE,
};
use ::windows::Win32::System::Com::CoTaskMemFree;
use ::windows::Win32::UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

pub use super::{FOLDER_PREFIX, FOLDER_SDDL, STAGED_FILE as FILE_NAME, UPDATES_DIR};
const NAME_TRIES: usize = 8;

/// One install's folder and file. Cleans up on drop as well.
#[derive(Default)]
pub struct WinPlatform {
    dir: Option<PathBuf>,
    /// [`UPDATES_DIR`], checked and held while the folder in it lives.
    parent: Option<UpdatesParent>,
    /// The folder, held without delete sharing: nobody can rename or remove it.
    dir_handle: Option<File>,
    file: Option<PathBuf>,
    id: Option<FileId>,
}

impl WinPlatform {
    pub fn new() -> Self {
        Self::default()
    }
}

fn other(why: impl Into<String>) -> io::Error {
    io::Error::other(why.into())
}

/// A file's identity on this computer: volume serial number and file id.
type FileId = (u64, [u8; 16]);

/// The identity (128-bit id when Windows gives it, else the 64-bit index) and the attributes
/// of an open handle.
fn file_id(f: &File) -> io::Result<(FileId, u32)> {
    let h = HANDLE(f.as_raw_handle());
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: a live handle owned by `f` and a structure of the right type
    unsafe { GetFileInformationByHandle(h, &mut info) }.map_err(io::Error::other)?;
    let mut ex = FILE_ID_INFO::default();
    // SAFETY: the same handle, and a buffer of the size given for `FileIdInfo`
    let r = unsafe {
        GetFileInformationByHandleEx(
            h,
            FileIdInfo,
            &mut ex as *mut FILE_ID_INFO as *mut c_void,
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    };
    let id = match r {
        Ok(()) => (ex.VolumeSerialNumber, ex.FileId.Identifier),
        Err(_) => {
            let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
            let mut id = [0u8; 16];
            id[..8].copy_from_slice(&index.to_le_bytes());
            (u64::from(info.dwVolumeSerialNumber), id)
        }
    };
    Ok((id, info.dwFileAttributes))
}

/// `%ProgramFiles%` (the 64-bit one in a 64-bit program).
fn program_files() -> io::Result<PathBuf> {
    // SAFETY: a known folder id; the returned string is freed below
    let p = unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None) }
        .map_err(io::Error::other)?;
    // SAFETY: a NUL-terminated string from the call above, read before it is freed
    let s = unsafe { p.to_string() };
    // SAFETY: allocated by SHGetKnownFolderPath with the COM allocator
    unsafe { CoTaskMemFree(Some(p.0 as *const c_void)) };
    Ok(PathBuf::from(s.map_err(io::Error::other)?))
}

/// Makes `path` with [`FOLDER_SDDL`]; `Ok(false)` when the name is taken.
fn make_dir(path: &Path) -> io::Result<bool> {
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: a NUL-terminated string and an out pointer; `sd` is freed with LocalFree below
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &HSTRING::from(FOLDER_SDDL),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
    }
    .map_err(io::Error::other)?;
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: false.into(),
    };
    // SAFETY: a NUL-terminated path and a valid security descriptor for the call
    let r = unsafe { CreateDirectoryW(&HSTRING::from(path.as_os_str()), Some(&sa)) };
    // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW
    unsafe { LocalFree(Some(HLOCAL(sd.0))) };
    match r {
        Ok(()) => Ok(true),
        Err(e) if e.code() == ERROR_ALREADY_EXISTS.to_hresult() => Ok(false),
        Err(e) => Err(io::Error::other(e)),
    }
}

impl Platform for WinPlatform {
    type Staged = File;
    type Held = File;

    fn create(&mut self) -> io::Result<File> {
        let parent = UpdatesParent::open(true)?;
        let base = parent.path.clone();
        self.parent = Some(parent);
        for _ in 0..NAME_TRIES {
            let d = base.join(format!("{FOLDER_PREFIX}{:016x}", rand::random::<u64>()));
            if make_dir(&d)? {
                self.dir = Some(d);
                break;
            }
        }
        let dir = self
            .dir
            .clone()
            .ok_or_else(|| other("no free folder name"))?;
        let h = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&dir)?;
        let (_, attrs) = file_id(&h)?;
        if attrs & FILE_ATTRIBUTE_DIRECTORY.0 == 0 || attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err(other("the update folder is not a plain folder"));
        }
        self.dir_handle = Some(h);
        let path = dir.join(FILE_NAME);
        let f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&path)?;
        self.file = Some(path);
        self.id = Some(file_id(&f)?.0);
        Ok(f)
    }

    // The gap (R2.29 W11/W11b): between `drop(staged)` and the share-READ open below, no handle
    // holds the file, and an administrator-level process can rename, replace, rewrite or open
    // it. Each outcome is a refusal, never other bytes installed: a replaced file has another
    // id (refused here), bytes rewritten in place fail check_held's hash through the held
    // handle, and a writer still open makes this open fail with a sharing violation (32).
    // Win32 has no gapless switch from the share-0 writer to a share-READ reader: while a
    // handle with write access is open, a second open must share WRITE ("Creating and Opening
    // Files", https://learn.microsoft.com/en-us/windows/win32/fileio/creating-and-opening-files),
    // and ReOpenFile has the same rule ("You cannot request a sharing mode that conflicts with
    // the access mode specified in a previous open request whose handle is still open",
    // https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-reopenfile). A held
    // handle that shares WRITE would let anyone write once the writer is gone: worse than the gap.
    fn reopen(&mut self, staged: File) -> io::Result<File> {
        staged.sync_all()?;
        drop(staged);
        let path = self.file.as_ref().ok_or_else(|| other("no file"))?;
        let f = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path)?;
        let (id, attrs) = file_id(&f)?;
        if Some(id) != self.id || attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err(other("the update file was replaced"));
        }
        Ok(f)
    }

    fn signer(&mut self, held: &File) -> Result<SignerInfo, String> {
        let path = HSTRING::from(self.file.as_ref().ok_or("no file")?.as_os_str());
        let mut file_info = WINTRUST_FILE_INFO {
            cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: PCWSTR(path.as_ptr()),
            hFile: HANDLE(held.as_raw_handle()),
            pgKnownSubject: std::ptr::null_mut(),
        };
        let mut data = WINTRUST_DATA {
            cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
            dwUIChoice: WTD_UI_NONE,
            fdwRevocationChecks: WTD_REVOKE_WHOLECHAIN,
            dwUnionChoice: WTD_CHOICE_FILE,
            Anonymous: WINTRUST_DATA_0 {
                pFile: &mut file_info,
            },
            dwStateAction: WTD_STATEACTION_VERIFY,
            dwProvFlags: WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT,
            ..Default::default()
        };
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let no_user = HWND(INVALID_HANDLE_VALUE.0);
        // SAFETY: `data` points at `file_info` and `path`, both alive across both calls
        let status =
            unsafe { WinVerifyTrust(no_user, &mut action, &mut data as *mut _ as *mut c_void) };
        let result = if status != 0 {
            Err(format!(
                "Windows does not trust its signature (0x{:08x})",
                status as u32
            ))
        } else {
            // SAFETY: the state data of a successful verify, read before the close below
            unsafe { read_signer(data.hWVTStateData) }
        };
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        // SAFETY: frees the state data of the verify call above
        unsafe { WinVerifyTrust(no_user, &mut action, &mut data as *mut _ as *mut c_void) };
        result
    }

    fn run_msiexec(&mut self, _held: &File) -> io::Result<u32> {
        let path = self.file.as_ref().ok_or_else(|| other("no file"))?;
        let path = path
            .to_str()
            .ok_or_else(|| other("the folder path is not text"))?;
        let msiexec = crate::platform::windows::system_dir().join("msiexec.exe");
        let status = std::process::Command::new(msiexec)
            .args(msiexec_args(path))
            .status()?;
        status
            .code()
            .map(|c| c as u32)
            .ok_or_else(|| other("Windows Installer gave no exit code"))
    }

    fn clean_up(&mut self) {
        if let Some(f) = self.file.take() {
            if let Err(e) = remove_retrying(|| std::fs::remove_file(&f)) {
                eprintln!("pyrovision: {} left for the next sweep: {e}", f.display());
            }
        }
        self.dir_handle = None;
        if let Some(d) = self.dir.take() {
            let _ = remove_retrying(|| std::fs::remove_dir(&d));
        }
        self.id = None;
        self.parent = None;
    }
}

impl Drop for WinPlatform {
    fn drop(&mut self) {
        self.clean_up();
    }
}

/// The primary signer's leaf certificate, from a successful verify's state data.
unsafe fn read_signer(state: HANDLE) -> Result<SignerInfo, String> {
    let none = || "Windows gave no signer certificate".to_string();
    // SAFETY (whole function): the caller's state data stays alive until its close call; each
    // pointer is checked before it is read, and counts are checked before index 0
    unsafe {
        let prov = WTHelperProvDataFromStateData(state);
        if prov.is_null() {
            return Err(none());
        }
        let sgnr = WTHelperGetProvSignerFromChain(prov, 0, false, 0);
        if sgnr.is_null() {
            return Err(none());
        }
        let chain = (*sgnr).pChainContext;
        if chain.is_null() || (*chain).cChain == 0 || (*chain).rgpChain.is_null() {
            return Err(none());
        }
        let simple = *(*chain).rgpChain;
        if simple.is_null() || (*simple).cElement == 0 || (*simple).rgpElement.is_null() {
            return Err(none());
        }
        let elem = *(*simple).rgpElement;
        if elem.is_null() || (*elem).pCertContext.is_null() {
            return Err(none());
        }
        let cert = (*elem).pCertContext;
        Ok(SignerInfo {
            ekus: ekus(cert),
            organization: organization(cert),
        })
    }
}

/// The certificate's EKU extension; empty when it has none or it cannot be read (refused
/// later: the pinned profile EKU is then missing).
unsafe fn ekus(cert: *const CERT_CONTEXT) -> Vec<String> {
    let flag = CERT_FIND_EXT_ONLY_ENHKEY_USAGE_FLAG.0;
    let mut n = 0u32;
    // SAFETY (whole function): a live certificate; the buffer is the size the first call gave,
    // 8-byte aligned for CTL_USAGE's pointers
    unsafe {
        if CertGetEnhancedKeyUsage(cert, flag, None, &mut n).is_err() || n == 0 {
            return vec![];
        }
        let mut buf = vec![0u64; (n as usize).div_ceil(8)];
        let usage = buf.as_mut_ptr() as *mut CTL_USAGE;
        if CertGetEnhancedKeyUsage(cert, flag, Some(usage), &mut n).is_err() {
            return vec![];
        }
        let u = &*usage;
        if u.rgpszUsageIdentifier.is_null() {
            return vec![];
        }
        (0..u.cUsageIdentifier as usize)
            .filter_map(|i| (*u.rgpszUsageIdentifier.add(i)).to_string().ok())
            .collect()
    }
}

/// The subject's first organization (`O=`), if any.
unsafe fn organization(cert: *const CERT_CONTEXT) -> Option<String> {
    let oid = Some(szOID_ORGANIZATION_NAME.0 as *const c_void);
    // SAFETY (whole function): a live certificate; the buffer is the length the first call
    // gave, which counts the final NUL (1 means none)
    unsafe {
        let n = CertGetNameStringW(cert, CERT_NAME_ATTR_TYPE, 0, oid, None);
        if n <= 1 {
            return None;
        }
        let mut buf = vec![0u16; n as usize];
        let m = CertGetNameStringW(cert, CERT_NAME_ATTR_TYPE, 0, oid, Some(&mut buf));
        if m <= 1 || m > n {
            return None;
        }
        String::from_utf16(&buf[..m as usize - 1]).ok()
    }
}

// ------------------------------------------------------------------ the update button (R2.58)
//
// `update-install` (from the installed program) sweeps stale update folders, copies this
// program into a new admin-only folder and runs `update-wait` from that copy, outside
// INSTALLDIR (R2.29 W18 passed this way; W18i: Restart Manager closes a waiter inside
// INSTALLDIR). The rules are `crate::release_update`'s; here Windows is asked and acted on.

use crate::platform::admin;
use crate::release_update::{
    self as ru, exit, sweep_action, FolderFacts, SweepAction, UpdateDeps, SWEEP_FILES, WAITER_EXE,
};
use ::windows::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo, SE_FILE_OBJECT,
};
use ::windows::Win32::Security::{DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION};
use ::windows::Win32::Storage::FileSystem::{
    FileDispositionInfo, GetFinalPathNameByHandleW, SetFileInformationByHandle, DELETE,
    FILE_DISPOSITION_INFO, FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
    READ_CONTROL,
};

/// Opens a folder (or whatever has that name) without following a reparse point:
/// FILE_FLAG_OPEN_REPARSE_POINT, "Normal reparse point processing will not occur; CreateFile
/// will attempt to open the reparse point"
/// (<https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createfilew>).
/// With `delete`, the handle may remove it and nobody else may open it for delete meanwhile
/// (no FILE_SHARE_DELETE); an open that conflicts with a running install's or waiter's handle
/// fails with a sharing violation (R2.29 W21).
fn open_no_follow(path: &Path, delete: bool) -> io::Result<File> {
    let access = READ_CONTROL.0 | FILE_READ_ATTRIBUTES.0 | if delete { DELETE.0 } else { 0 };
    let share =
        FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | if delete { 0 } else { FILE_SHARE_DELETE.0 };
    OpenOptions::new()
        .access_mode(access)
        .share_mode(share)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
}

/// The owner and DACL of an open handle as SDDL. `GetSecurityInfo` needs READ_CONTROL on the
/// handle and its buffer is freed with LocalFree
/// (<https://learn.microsoft.com/en-us/windows/win32/api/aclapi/nf-aclapi-getsecurityinfo>);
/// so is the string
/// (<https://learn.microsoft.com/en-us/windows/win32/api/sddl/nf-sddl-convertsecuritydescriptortostringsecuritydescriptorw>).
fn owner_dacl_sddl(f: &File) -> Option<String> {
    let info = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: a live handle with READ_CONTROL; `sd` is freed with LocalFree below
    let e = unsafe {
        GetSecurityInfo(
            HANDLE(f.as_raw_handle()),
            SE_FILE_OBJECT,
            info,
            None,
            None,
            None,
            None,
            Some(&mut sd),
        )
    };
    if e.0 != 0 {
        return None;
    }
    let mut s = ::windows::core::PWSTR::null();
    // SAFETY: `sd` from the call above; `s` freed with LocalFree below
    let r = unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            sd,
            SDDL_REVISION_1,
            info,
            &mut s,
            None,
        )
    };
    // SAFETY: a NUL-terminated string from the call, read before it is freed
    let out = r.ok().and_then(|()| unsafe { s.to_string() }.ok());
    // SAFETY: both allocated by the calls above
    unsafe {
        LocalFree(Some(HLOCAL(sd.0)));
        if !s.is_null() {
            LocalFree(Some(HLOCAL(s.0 as *mut c_void)));
        }
    }
    out
}

/// What the sweep's rules need about an open handle.
fn folder_facts(f: &File) -> io::Result<FolderFacts> {
    let (_, attrs) = file_id(f)?;
    Ok(FolderFacts {
        directory: attrs & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
        reparse_point: attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0,
        sddl: owner_dacl_sddl(f),
    })
}

/// Removes what an open handle names: FILE_DISPOSITION_INFO, "Set to TRUE to delete the file"
/// (<https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_disposition_info>);
/// it goes when the last handle closes. ASSUMED (the page does not say; verified in the test
/// host's VM run): a folder that is not empty is refused, and the handle needs DELETE.
fn delete_by_handle(f: &File) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: a live handle and a structure of the size given
    unsafe {
        SetFileInformationByHandle(
            HANDLE(f.as_raw_handle()),
            FileDispositionInfo,
            &info as *const FILE_DISPOSITION_INFO as *const c_void,
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    }
    .map_err(io::Error::other)
}

/// The path an open handle names now, from Windows (`\\?\` form,
/// <https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-getfinalpathnamebyhandlew>).
fn final_path(f: &File) -> io::Result<PathBuf> {
    let mut buf = vec![0u16; 1024];
    // SAFETY: a live handle and a buffer of the length given
    let n = unsafe {
        GetFinalPathNameByHandleW(HANDLE(f.as_raw_handle()), &mut buf, FILE_NAME_NORMALIZED)
    } as usize;
    if n == 0 || n >= buf.len() {
        return Err(other("Windows gave no path for the folder"));
    }
    Ok(PathBuf::from(
        String::from_utf16(&buf[..n]).map_err(io::Error::other)?,
    ))
}

/// One file the sweep may remove: opened without following a reparse point, never a folder,
/// and not while anyone else has it open (share 0).
fn remove_swept_file(path: &Path) -> Result<(), String> {
    let f = match OpenOptions::new()
        .access_mode(DELETE.0 | FILE_READ_ATTRIBUTES.0)
        .share_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{} left: {e}", path.display())),
    };
    let (_, attrs) = file_id(&f).map_err(|e| e.to_string())?;
    if attrs & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
        return Err(format!("{} left: a folder", path.display()));
    }
    delete_by_handle(&f).map_err(|e| format!("{} left: {e}", path.display()))
}

/// Removes with `remove` until it works or the file is gone, for up to 10 s (100 tries): after
/// `msiexec` ends, Windows Installer or an antivirus may still have the file open for a moment
/// (R2.58 review M1), and an exited program's image is let go of a moment after it ends.
fn remove_retrying(remove: impl Fn() -> io::Result<()>) -> io::Result<()> {
    let mut last = Ok(());
    for _ in 0..100 {
        match remove() {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => last = Err(e),
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    last
}

/// [`UPDATES_DIR`] in `%ProgramFiles%`, open without following a reparse point and held
/// without delete sharing (nobody can rename or remove it meanwhile; two runs may hold it at
/// once), and checked through that handle: a plain folder, owner Administrators or SYSTEM,
/// exactly [`FOLDER_SDDL`] (R2.58 review H1). Anything else is refused, never repaired.
pub struct UpdatesParent {
    pub path: PathBuf,
    _handle: File,
}

impl UpdatesParent {
    /// With `make`, the folder is made first when it is not there (with [`FOLDER_SDDL`]).
    pub fn open(make: bool) -> io::Result<UpdatesParent> {
        let path = program_files()?.join(UPDATES_DIR);
        if make {
            make_dir(&path)?;
        }
        let h = OpenOptions::new()
            .access_mode(READ_CONTROL.0 | FILE_READ_ATTRIBUTES.0)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&path)?;
        let facts = folder_facts(&h)?;
        if let SweepAction::Leave(why) = sweep_action(&facts) {
            return Err(other(format!(
                "{} refused: {why} (owner and access list {})",
                path.display(),
                facts.sddl.as_deref().unwrap_or("unreadable")
            )));
        }
        Ok(UpdatesParent { path, _handle: h })
    }
}

/// The sweep (R2.29 review F4), run by each `update-install`: stale `Pyrovision-update-*`
/// folders in `base` ([`UPDATES_DIR`]) that this Host made, and only those. Never follows a
/// junction or any reparse point, never removes one, never recurses, and leaves a folder a
/// running install or waiter holds (W21). Returns one line per folder looked at, for the log.
pub fn sweep_stale(base: &Path) -> Vec<String> {
    let mut log = Vec::new();
    let Ok(entries) = std::fs::read_dir(base) else {
        return log;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !ru::is_update_folder_name(&name) {
            continue;
        }
        let path = base.join(&name);
        let h = match open_no_follow(&path, true) {
            Ok(h) => h,
            Err(e) => {
                log.push(format!("{name} left: in use or not ours ({e})"));
                continue;
            }
        };
        let facts = match folder_facts(&h) {
            Ok(f) => f,
            Err(e) => {
                log.push(format!("{name} left: {e}"));
                continue;
            }
        };
        if let SweepAction::Leave(why) = sweep_action(&facts) {
            log.push(format!("{name} left: {why}"));
            continue;
        }
        let dir = match final_path(&h) {
            Ok(d) => d,
            Err(e) => {
                log.push(format!("{name} left: {e}"));
                continue;
            }
        };
        let mut kept = None;
        for f in SWEEP_FILES {
            if let Err(why) = remove_swept_file(&dir.join(f)) {
                kept = Some(why);
            }
        }
        if let Some(why) = kept {
            log.push(why);
            continue;
        }
        log.push(match delete_by_handle(&h) {
            Ok(()) => format!("{name} removed"),
            Err(e) => format!("{name} left: {e}"),
        });
    }
    log
}

/// The folder `dir` is one this Host made: a plain folder, owner Administrators or SYSTEM, the
/// update folder's access list.
fn our_folder(dir: &Path) -> bool {
    open_no_follow(dir, false)
        .and_then(|h| folder_facts(&h))
        .is_ok_and(|f| sweep_action(&f) == SweepAction::Remove)
}

/// The waiter's own trust rule: it runs as [`WAITER_EXE`] directly in one of our update
/// folders in [`UPDATES_DIR`] (itself checked, [`UpdatesParent`]), never anywhere else
/// (INSTALLDIR included).
pub fn waiter_trusted() -> bool {
    let (Ok(exe), Ok(parent)) = (std::env::current_exe(), UpdatesParent::open(false)) else {
        return false;
    };
    let base = &parent.path;
    let plain_file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(&exe)
        .and_then(|f| file_id(&f))
        .is_ok_and(|(_, a)| a & (FILE_ATTRIBUTE_DIRECTORY.0 | FILE_ATTRIBUTE_REPARSE_POINT.0) == 0);
    ru::waiter_exe_ok(base, &exe) && plain_file && exe.parent().is_some_and(our_folder)
}

/// The waiter's folder and its copy of this program; both removed on drop.
struct WaiterCopy {
    dir: PathBuf,
    exe: PathBuf,
    /// The folder, held without delete sharing while the waiter runs (a sweep leaves it).
    handle: Option<File>,
}

impl WaiterCopy {
    fn make(base: &Path, src: &Path) -> io::Result<WaiterCopy> {
        let mut dir = None;
        for _ in 0..NAME_TRIES {
            let d = base.join(format!("{FOLDER_PREFIX}{:016x}", rand::random::<u64>()));
            if make_dir(&d)? {
                dir = Some(d);
                break;
            }
        }
        let dir = dir.ok_or_else(|| other("no free folder name"))?;
        let exe = dir.join(WAITER_EXE);
        let mut w = WaiterCopy {
            dir,
            exe,
            handle: None,
        };
        let h = open_no_follow(&w.dir, true)?;
        if sweep_action(&folder_facts(&h)?) != SweepAction::Remove {
            return Err(other("the waiter's folder is not one Pyrovision made"));
        }
        w.handle = Some(h);
        let mut from = File::open(src)?;
        let mut to = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&w.exe)?;
        io::copy(&mut from, &mut to)?;
        to.sync_all()?;
        Ok(w)
    }
}

impl Drop for WaiterCopy {
    fn drop(&mut self) {
        // The waiter has exited; its image may take a moment to be let go of
        let _ = remove_retrying(|| std::fs::remove_file(&self.exe));
        if let Some(h) = self.handle.take() {
            if delete_by_handle(&h).is_err() {
                eprintln!(
                    "pyrovision --admin update-install: {} left for the next sweep",
                    self.dir.display()
                );
            }
        }
    }
}

/// `update-install`: [`UPDATES_DIR`] checked (made the first time), the sweep, then the waiter
/// copy runs `update-wait` and its exit code is this one's.
pub fn update_install(version_code: u64) -> i32 {
    let parent = match UpdatesParent::open(true) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("pyrovision --admin update-install: the updates folder: {e}");
            return exit::IO;
        }
    };
    let base = parent.path.clone();
    for line in sweep_stale(&base) {
        eprintln!("pyrovision --admin update-install: sweep: {line}");
    }
    let me = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("pyrovision --admin update-install: own path: {e}");
            return exit::IO;
        }
    };
    let copy = match WaiterCopy::make(&base, &me) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("pyrovision --admin update-install: the waiter's copy: {e}");
            return exit::IO;
        }
    };
    let args = admin::to_args(&admin::Verb::UpdateWait { version_code });
    // Its current folder its own admin-only one, not the caller's: a DLL Windows looks for in
    // the current folder (when SafeDllSearchMode puts it after the system folders, or in
    // SearchPath) can only be found where users cannot write
    // (<https://learn.microsoft.com/en-us/windows/win32/dlls/dynamic-link-library-search-order>).
    // Its own process group and no share of this copy's console (DETACHED_PROCESS: "the new
    // process does not inherit its parent's console"; CREATE_NEW_PROCESS_GROUP;
    // <https://learn.microsoft.com/en-us/windows/win32/procthread/process-creation-flags>):
    // in the VM (review M1) the waiter's log stopped when Restart Manager closed this copy, and
    // the install's own folder stayed; a console-subsystem build shares the console with this copy
    // otherwise (why it was closed with it: ASSUMED, the fix-round VM run's B3 checks the result).
    use ::windows::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS};
    use std::os::windows::process::CommandExt;
    let code = match std::process::Command::new(&copy.exe)
        .args(args)
        .current_dir(&copy.dir)
        .creation_flags(DETACHED_PROCESS.0 | CREATE_NEW_PROCESS_GROUP.0)
        .status()
    {
        Ok(s) => s.code().unwrap_or(exit::IO),
        Err(e) => {
            eprintln!("pyrovision --admin update-install: starting the waiter: {e}");
            exit::IO
        }
    };
    drop(copy);
    code
}

/// `update-wait`, already trusted ([`waiter_trusted`]): the client's own check, then the
/// install with `deps.policy()` (`&SIGNER` in every product build).
pub fn update_wait<D: UpdateDeps>(deps: &D, version_code: u64) -> i32 {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("pyrovision --admin update-wait: {e}");
            return exit::IO;
        }
    };
    let mut client = match deps.client() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("pyrovision --admin update-wait: no update client: {e}");
            return exit::NOT_OFFERED;
        }
    };
    let mut p = WinPlatform::new();
    let r = rt.block_on(ru::install_offered(
        &mut client,
        &mut p,
        version_code,
        deps.policy(),
    ));
    if let Err(e) = &r {
        eprintln!("pyrovision --admin update-wait: {e}");
    }
    ru::exit_code(&r)
}
