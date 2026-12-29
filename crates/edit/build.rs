//! Compiles the shaders once at build time, so the recorder never loads a shader compiler.

use std::{env, ffi::CString, fs, path::Path};
use windows::Win32::Graphics::Direct3D::{Fxc::*, ID3DBlob, ID3DInclude};
use windows::core::PCSTR;

const SHADERS: [(&str, &str); 10] = [
    ("vs_quad", "vs_5_0"),
    ("vs_full", "vs_5_0"),
    ("ps_layer", "ps_5_0"),
    ("ps_effect", "ps_5_0"),
    ("ps_half", "ps_5_0"),
    ("ps_area", "ps_5_0"),
    ("ps_transition", "ps_5_0"),
    ("ps_blend", "ps_5_0"),
    ("ps_final", "ps_5_0"),
    ("ps_copy", "ps_5_0"),
];

fn main() {
    println!("cargo::rerun-if-changed=src/shaders/edit.hlsl");
    println!("cargo::rerun-if-changed=build.rs");
    let source = fs::read("src/shaders/edit.hlsl").expect("read edit.hlsl");
    let out = env::var("OUT_DIR").expect("OUT_DIR");
    for (entry, target) in SHADERS {
        let code = compile(&source, entry, target);
        fs::write(Path::new(&out).join(format!("{entry}.cso")), code).expect("write shader");
    }
}

fn compile(source: &[u8], entry: &str, target: &str) -> Vec<u8> {
    let (entry_c, target_c) = (CString::new(entry).unwrap(), CString::new(target).unwrap());
    let (mut code, mut errors): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None::<&ID3DInclude>,
            PCSTR(entry_c.as_ptr().cast()),
            PCSTR(target_c.as_ptr().cast()),
            D3DCOMPILE_OPTIMIZATION_LEVEL3 | D3DCOMPILE_ENABLE_STRICTNESS,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(e) = result {
        let text = errors.map(|b| String::from_utf8_lossy(blob(&b)).into_owned());
        panic!("{entry}: {e}\n{}", text.unwrap_or_default());
    }
    blob(&code.expect("compiled shader")).to_vec()
}

fn blob(b: &ID3DBlob) -> &[u8] {
    unsafe { std::slice::from_raw_parts(b.GetBufferPointer().cast(), b.GetBufferSize()) }
}
