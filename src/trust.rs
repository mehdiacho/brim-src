//! Checks a downloaded add-on before it may run: its SHA-256 against the catalogue, and an
//! Authenticode signature by Brim's own certificate (`packaging/Brim.cer`, pinned here byte for
//! byte, so a look-alike "CN=Mehdi Acho" from someone else is refused).
//!
//! The file is checked through a `Held` handle that nothing else can write, rename or delete
//! through while it's open, and Brim starts the add-on while still holding it, so what was checked
//! is what runs.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::*;
use windows::Win32::Security::WinTrust::*;
use windows::Win32::Storage::FileSystem::{FILE_SHARE_READ, GETFINALPATHNAMEBYHANDLE_FLAGS, GetFinalPathNameByHandleW};
use windows::Win32::System::Threading::{PROCESS_NAME_WIN32, QueryFullProcessImageNameW};
use windows::core::{HRESULT, HSTRING, PCWSTR, PWSTR};

/// The release certificate's public half, the only signer Brim accepts for downloads.
pub const BRIM_CERT: &[u8] = include_bytes!("../packaging/Brim.cer");

/// Why a file was refused.
#[derive(Debug, PartialEq)]
pub enum Refusal {
    /// It couldn't be opened or read.
    Unreadable(String),
    /// Its SHA-256 isn't the one the catalogue lists.
    Hash(String),
    /// It carries no signature at all.
    Unsigned,
    /// The signature is broken: the file was changed after signing, or the signature is malformed.
    BadSignature(u32),
    /// Validly signed, but not by Brim's certificate.
    WrongSigner,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Refusal::Unreadable(e) => write!(f, "Couldn't read it: {e}"),
            Refusal::Hash(_) => write!(f, "Its checksum didn't match"),
            Refusal::Unsigned => write!(f, "It isn't signed"),
            Refusal::BadSignature(code) => write!(f, "Its signature is broken ({code:#010x})"),
            Refusal::WrongSigner => write!(f, "It isn't signed by Brim"),
        }
    }
}

/// A file open for reading that no one can write, rename or delete while this is held.
pub struct Held {
    file: File,
    pub path: PathBuf,
}

impl Held {
    pub fn open(path: &Path) -> Result<Held, Refusal> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(path)
            .map_err(|e| Refusal::Unreadable(e.to_string()))?;
        Ok(Held { file, path: path.to_path_buf() })
    }

    /// Its SHA-256, lower-case hex.
    pub fn sha256(&mut self) -> Result<String, Refusal> {
        let mut bytes = Vec::new();
        self.file.seek(SeekFrom::Start(0)).and_then(|_| self.file.read_to_end(&mut bytes)).map_err(|e| Refusal::Unreadable(e.to_string()))?;
        crate::update::sha256(&bytes).map_err(|e| Refusal::Unreadable(e.message()))
    }

    /// The file's own path as Windows resolves it, links and all.
    fn final_path(&self) -> Option<String> {
        let mut buf = vec![0u16; 1024];
        let n = unsafe { GetFinalPathNameByHandleW(HANDLE(self.file.as_raw_handle()), &mut buf, GETFINALPATHNAMEBYHANDLE_FLAGS(0)) } as usize;
        (n > 0 && n < buf.len()).then(|| String::from_utf16_lossy(&buf[..n]).trim_start_matches(r"\\?\").to_lowercase())
    }

    /// Whether `process` (started, still suspended) is running this very file, not one swapped in
    /// at the same path.
    pub fn is_image_of(&self, process: HANDLE) -> bool {
        let mut buf = vec![0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n) }.is_ok();
        let image = String::from_utf16_lossy(&buf[..n as usize]).to_lowercase();
        // The process's name comes without links resolved; resolve it the same way.
        let resolved = Held::open(Path::new(&image)).ok().and_then(|h| h.final_path());
        ok && resolved.is_some() && resolved == self.final_path()
    }
}

/// Checks a held file: its hash (when the catalogue gave one) and then its signature, which must
/// be by `pin` (normally `BRIM_CERT`).
pub fn check(held: &mut Held, sha256: Option<&str>, pin: &[u8]) -> Result<(), Refusal> {
    if let Some(want) = sha256 {
        let got = held.sha256()?;
        if !got.eq_ignore_ascii_case(want) {
            return Err(Refusal::Hash(got));
        }
    }
    signed_by(held, pin)
}

fn signed_by(held: &Held, pin: &[u8]) -> Result<(), Refusal> {
    let path = HSTRING::from(held.path.as_os_str());
    let mut info = WINTRUST_FILE_INFO { cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32, pcwszFilePath: PCWSTR(path.as_ptr()), hFile: HANDLE(held.file.as_raw_handle()), pgKnownSubject: std::ptr::null_mut() };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        // Brim's certificate is self-signed, with no revocation list to ask.
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_DISABLE_MD2_MD4,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let no_ui = HWND(INVALID_HANDLE_VALUE.0);
    let hr = HRESULT(unsafe { WinVerifyTrust(no_ui, &mut action, &mut data as *mut _ as _) });
    let verdict = unsafe { judge(hr, data.hWVTStateData, pin) };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    unsafe { WinVerifyTrust(no_ui, &mut action, &mut data as *mut _ as _) };
    verdict
}

/// Reads WinVerifyTrust's answer. On a PC that hasn't installed Brim's certificate the answer is
/// "untrusted root", which is fine as long as the file's digest and the signature itself checked
/// out and the only certificate is exactly the pinned, self-signed one: the pin is the trust.
unsafe fn judge(hr: HRESULT, state: HANDLE, pin: &[u8]) -> Result<(), Refusal> {
    let untrusted_root = hr == CERT_E_UNTRUSTEDROOT;
    match hr {
        S_OK | CERT_E_UNTRUSTEDROOT => {}
        TRUST_E_NOSIGNATURE | TRUST_E_SUBJECT_FORM_UNKNOWN | TRUST_E_PROVIDER_UNKNOWN => return Err(Refusal::Unsigned),
        _ => return Err(Refusal::BadSignature(hr.0 as u32)),
    }
    let bad = Err(Refusal::BadSignature(hr.0 as u32));
    let prov = unsafe { WTHelperProvDataFromStateData(state) };
    if prov.is_null() {
        return bad;
    }
    let prov = unsafe { &*prov };
    if untrusted_root {
        // Every step up to the certificate chain must have passed.
        let steps = unsafe { std::slice::from_raw_parts(prov.padwTrustStepErrors, prov.cdwTrustStepErrors as usize) };
        let passed = |step: u32| steps.get(step as usize).is_some_and(|&e| e == 0);
        if prov.padwTrustStepErrors.is_null() || !passed(TRUSTERROR_STEP_FINAL_WVTINIT) || !passed(TRUSTERROR_STEP_FINAL_OBJPROV) || !passed(TRUSTERROR_STEP_FINAL_SIGPROV) {
            return bad;
        }
    }
    if prov.csSigners != 1 {
        return Err(Refusal::WrongSigner);
    }
    let signer = unsafe { WTHelperGetProvSignerFromChain(prov as *const _ as *mut _, 0, false, 0) };
    if signer.is_null() {
        return bad;
    }
    let signer = unsafe { &mut *signer };
    let leaf = unsafe { WTHelperGetProvCertFromChain(signer, 0) };
    if leaf.is_null() || unsafe { (*leaf).pCert.is_null() } {
        return bad;
    }
    let leaf = unsafe { &*leaf };
    let cert = unsafe { &*leaf.pCert };
    let der = unsafe { std::slice::from_raw_parts(cert.pbCertEncoded, cert.cbCertEncoded as usize) };
    if der != pin {
        return Err(Refusal::WrongSigner);
    }
    if untrusted_root && (signer.csCertChain != 1 || !leaf.fSelfSigned.as_bool() || leaf.dwConfidence & CERT_CONFIDENCE_SIG == 0) {
        return Err(Refusal::WrongSigner);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &[u8] = include_bytes!("testdata/addons/good.exe");
    const OTHER: &[u8] = include_bytes!("testdata/addons/other.exe");
    const UNSIGNED: &[u8] = include_bytes!("testdata/addons/unsigned.exe");
    const OTHER_CERT: &[u8] = include_bytes!("testdata/addons/other.cer");

    /// Writes `bytes` to a fresh file in a test folder of its own.
    fn fixture(name: &str, bytes: &[u8]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("brim-trust-{}-{name}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join(format!("{name}.exe"));
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn sha(bytes: &[u8]) -> String {
        crate::update::sha256(bytes).unwrap()
    }

    /// A byte flipped in the DOS stub, which the signature covers.
    fn tampered(bytes: &[u8]) -> Vec<u8> {
        let mut b = bytes.to_vec();
        b[0x50] ^= 0x20;
        b
    }

    fn verdict(name: &str, bytes: &[u8], sha256: Option<&str>, pin: &[u8]) -> Result<(), Refusal> {
        let p = fixture(name, bytes);
        let mut held = Held::open(&p).unwrap();
        check(&mut held, sha256, pin)
    }

    #[test]
    fn accepts_brims_own_signature() {
        assert_eq!(verdict("good", GOOD, Some(&sha(GOOD)), BRIM_CERT), Ok(()));
    }

    #[test]
    fn accepts_a_pinned_signer_whose_root_isnt_installed() {
        // The throwaway certificate isn't trusted on any PC: this is the path most users take.
        assert_eq!(verdict("other-pinned", OTHER, None, OTHER_CERT), Ok(()));
    }

    #[test]
    fn refuses_a_tampered_hash() {
        let wrong = sha(UNSIGNED);
        assert!(matches!(verdict("hash", GOOD, Some(&wrong), BRIM_CERT), Err(Refusal::Hash(_))));
    }

    #[test]
    fn refuses_a_file_changed_after_signing() {
        // Its hash matches what a tampered catalogue might list, so only the signature stops it.
        let bad = tampered(GOOD);
        // TRUST_E_BAD_DIGEST.
        assert_eq!(verdict("tampered", &bad, Some(&sha(&bad)), BRIM_CERT), Err(Refusal::BadSignature(0x8009_6010)));
        // The same with a signer whose root isn't installed.
        let bad = tampered(OTHER);
        let e = verdict("tampered-other", &bad, None, OTHER_CERT);
        assert!(matches!(e, Err(Refusal::BadSignature(0x8009_6010))), "{e:?}");
    }

    #[test]
    fn refuses_the_wrong_signer() {
        // Also "CN=Mehdi Acho", but a different key.
        assert_eq!(verdict("wrong", OTHER, Some(&sha(OTHER)), BRIM_CERT), Err(Refusal::WrongSigner));
        assert_eq!(verdict("wrong-pin", GOOD, None, OTHER_CERT), Err(Refusal::WrongSigner));
    }

    #[test]
    fn refuses_an_unsigned_file() {
        assert_eq!(verdict("unsigned", UNSIGNED, Some(&sha(UNSIGNED)), BRIM_CERT), Err(Refusal::Unsigned));
    }

    #[test]
    fn a_held_file_cant_be_swapped() {
        let p = fixture("held", GOOD);
        let held = Held::open(&p).unwrap();
        assert!(std::fs::write(&p, UNSIGNED).is_err());
        assert!(std::fs::rename(&p, p.with_extension("old")).is_err());
        assert!(std::fs::remove_file(&p).is_err());
        drop(held);
        assert!(std::fs::remove_file(&p).is_ok());
    }

    #[test]
    fn starts_while_held_and_knows_its_image() {
        use windows::Win32::System::Threading::*;
        let p = fixture("run", GOOD);
        let held = Held::open(&p).unwrap();
        let si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let mut pi = PROCESS_INFORMATION::default();
        unsafe {
            CreateProcessW(&HSTRING::from(p.as_os_str()), None, None, None, false, CREATE_SUSPENDED, None, None, &si, &mut pi).unwrap();
            assert!(held.is_image_of(pi.hProcess));
            let other = Held::open(&fixture("not-run", GOOD)).unwrap();
            assert!(!other.is_image_of(pi.hProcess));
            ResumeThread(pi.hThread);
            WaitForSingleObject(pi.hProcess, 5000);
            let _ = CloseHandle(pi.hThread);
            let _ = CloseHandle(pi.hProcess);
        }
    }
}
