//! Windows: put the application icon (packaging/icons/emu.ico, made by
//! tools/make_icons.py) and the version into emu.exe.

fn main() {
    // read at run time: env! would keep the folder the script was compiled in, and
    // cargo reuses a compiled build script after the source tree moves
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let icon = std::path::Path::new(&dir).join("../../packaging/icons/emu.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let ver = env!("CARGO_PKG_VERSION");
    let mut nums: Vec<u32> = ver.split(['.', '-']).filter_map(|s| s.parse().ok()).take(3).collect();
    nums.resize(4, 0);
    let num = nums.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(",");
    let icon_path = icon.canonicalize().unwrap_or(icon).to_string_lossy().trim_start_matches(r"\\?\").replace('\\', "\\\\");
    let rc = format!(
        r#"#pragma code_page(65001)
1 ICON "{icon_path}"
1 VERSIONINFO
FILEVERSION {num}
PRODUCTVERSION {num}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "emu retro PC emulator"
      VALUE "FileVersion", "{ver}"
      VALUE "ProductName", "emu"
      VALUE "ProductVersion", "{ver}"
      VALUE "OriginalFilename", "emu.exe"
      VALUE "InternalName", "emu"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("emu.rc");
    std::fs::write(&out, rc).unwrap();
    // only the emu binary gets the resource (tests and other targets do not need it)
    embed_resource::compile_for(&out, ["emu"], embed_resource::NONE).manifest_required().unwrap();
}
