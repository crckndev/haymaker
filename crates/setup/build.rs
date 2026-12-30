//! Packs the finished programs into the installer. `cargo xtask package` names their folder.
//! Without it, the installer is built without anything inside, and says so when it is started.

#[path = "src/pack.rs"]
#[allow(dead_code)]
mod pack;

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=src/pack.rs");
    println!("cargo:rerun-if-env-changed=HAYMAKER_FILES");
    let mut files = Vec::new();
    if let Some(folder) = std::env::var_os("HAYMAKER_FILES").map(PathBuf::from) {
        println!("cargo:rerun-if-changed={}", folder.display());
        for entry in std::fs::read_dir(&folder).expect("the folder with the programs") {
            let path = entry.expect("a file").path();
            println!("cargo:rerun-if-changed={}", path.display());
            let name = path.file_name().expect("a name").to_string_lossy();
            files.push((name.into_owned(), std::fs::read(&path).expect("a file")));
        }
        files.sort();
    }
    let packed = pack::pack(&files).expect("the files can be packed");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("a build script"));
    std::fs::write(out.join("files.bin"), packed).expect("the build folder can be written");
    resource::embed("Haymaker Setup");
    for argument in [
        "/MANIFEST:EMBED",
        "/MANIFESTUAC:level='asInvoker' uiAccess='false'",
        // The dialogs of Windows Vista and newer.
        "/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' \
         version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'",
        // An installer runs from the downloads folder. No library that lies there may be loaded.
        "/DEPENDENTLOADFLAG:0x800",
    ] {
        println!("cargo:rustc-link-arg-bins={argument}");
    }
}
