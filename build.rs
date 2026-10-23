//! Embed the icon and version info with the Windows SDK's rc.exe, passing the compiled .res
//! straight to the linker. Without the SDK the exe still builds, just without them.

use std::path::PathBuf;
use std::process::Command;

fn rc_exe() -> Option<PathBuf> {
    let root = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = std::fs::read_dir(&root)
        .ok()?
        .flatten()
        .map(|e| e.path().join("x64").join("rc.exe"))
        .filter(|p| p.exists())
        .collect();
    versions.sort();
    versions.pop()
}

fn main() {
    println!("cargo:rerun-if-changed=packaging/brim.ico");
    println!("cargo:rerun-if-changed=build.rs");
    let Some(rc) = rc_exe() else {
        println!("cargo:warning=rc.exe not found; building without icon and version info");
        return;
    };
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let ico = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("packaging").join("brim.ico");
    let version = env!("CARGO_PKG_VERSION");
    let mut parts: Vec<u32> = version.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    parts.resize(4, 0);
    let commas = parts.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(",");
    let script = format!(
        r#"1 ICON "{ico}"
1 VERSIONINFO
FILEVERSION {commas}
PRODUCTVERSION {commas}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Mehdi Acho"
      VALUE "FileDescription", "Brim"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "brim"
      VALUE "LegalCopyright", "MIT licence"
      VALUE "OriginalFilename", "brim.exe"
      VALUE "ProductName", "Brim"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        ico = ico.display().to_string().replace('\\', "\\\\"),
    );
    let rc_file = out.join("brim.rc");
    let res_file = out.join("brim.res");
    std::fs::write(&rc_file, script).unwrap();
    let status = Command::new(rc).arg("/nologo").arg("/fo").arg(&res_file).arg(&rc_file).status();
    match status {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bins={}", res_file.display()),
        _ => println!("cargo:warning=rc.exe failed; building without icon and version info"),
    }
}
