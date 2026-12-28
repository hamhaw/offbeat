// Cargo runs this before compiling. It puts three things inside the .exe:
// app.manifest, our icon, and the details Windows shows about the app, such as
// its version number.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

fn main() {
    let folder = env!("CARGO_MANIFEST_DIR");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=assets/offbeat.ico");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{folder}\\app.manifest");

    // Cargo tells us where to put files that we make while building.
    let made = PathBuf::from(env::var("OUT_DIR").unwrap());
    let script = made.join("offbeat.rc");
    let details = made.join("offbeat.res");
    fs::write(&script, describe(folder)).unwrap();

    // rc.exe comes with Microsoft's build tools, which Rust needs anyway. It
    // turns our description into something that can go inside the .exe.
    let result = Command::new(find_rc())
        .arg("/nologo")
        .arg("/fo")
        .arg(&details)
        .arg(&script)
        .status()
        .expect("couldn't run rc.exe");
    assert!(result.success(), "rc.exe couldn't read {script:?}");
    println!("cargo:rustc-link-arg-bins={}", details.display());
}

/// Writes the description of our icon and version, in rc.exe's own language.
fn describe(folder: &str) -> String {
    // The version comes from Cargo.toml, so there's only one place to change it.
    let version = env!("CARGO_PKG_VERSION");
    // Windows wants four numbers with commas, like 0,1,0,0.
    let numbers = format!("{},0", version.replace('.', ","));
    let icon = Path::new(folder).join("assets").join("offbeat.ico");
    // A \ has a special meaning in this language, so each one is doubled.
    let icon = icon.display().to_string().replace('\\', "\\\\");
    format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004
FILETYPE 1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "FileDescription", "Offbeat"
      VALUE "ProductName", "Offbeat"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
      VALUE "OriginalFilename", "offbeat.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    )
}

/// Finds the newest rc.exe on this PC.
fn find_rc() -> PathBuf {
    let programs = env::var("ProgramFiles(x86)").unwrap();
    let kits = Path::new(&programs).join("Windows Kits\\10\\bin");
    let mut found: Vec<PathBuf> = fs::read_dir(&kits)
        .expect("the Windows SDK isn't installed")
        .flatten()
        .map(|version| version.path().join("x64\\rc.exe"))
        .filter(|program| program.exists())
        .collect();
    // The folders are named after their versions, so the newest sorts last.
    found.sort();
    found.pop().expect("the Windows SDK has no rc.exe")
}
