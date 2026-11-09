//! The icon and the version block (from the repo's VERSION file) as Windows resources.

use std::path::PathBuf;

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).parent().unwrap().to_path_buf();
    let version = std::fs::read_to_string(root.join("VERSION")).unwrap_or_default().trim().to_string();
    let mut parts: Vec<u32> = version.split('.').filter_map(|p| p.parse().ok()).collect();
    parts.resize(3, 0);
    let icon = root.join("assets").join("icon").join("raphael-launcher.ico");
    let rc = format!(
        r#"#include <winver.h>
1 ICON "{icon}"
VS_VERSION_INFO VERSIONINFO
FILEVERSION {a},{b},{c},0
PRODUCTVERSION {a},{b},{c},0
FILEOS VOS_NT_WINDOWS32
FILETYPE VFT_APP
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "ProductName", "Raphael"
      VALUE "FileDescription", "Raphael desktop companion"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
      VALUE "OriginalFilename", "Raphael.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = icon.display().to_string().replace('\\', "\\\\"), a = parts[0], b = parts[1], c = parts[2]);
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("raphael.rc");
    std::fs::write(&out, rc).unwrap();
    embed_resource::compile(&out, embed_resource::NONE).manifest_optional().unwrap();
    println!("cargo:rerun-if-changed=../VERSION");
    println!("cargo:rerun-if-changed=../assets/icon/raphael-launcher.ico");
}
