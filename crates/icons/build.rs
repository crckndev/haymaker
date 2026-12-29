//! Packs the pictures in `svg` into one sorted table.

use std::fmt::Write;
use std::{env, fs, path::Path};

fn main() {
    println!("cargo::rerun-if-changed=svg");
    println!("cargo::rerun-if-changed=stickers.txt");
    let mut icons: Vec<(String, String)> = fs::read_dir("svg")
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .map(|path| {
            let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
            (name, fs::read_to_string(path).unwrap())
        })
        .collect();
    icons.sort();
    let mut code = String::from("static ICONS: &[(&str, &str)] = &[\n");
    for (name, svg) in icons {
        writeln!(code, "({name:?}, {:?}),", svg.trim()).unwrap();
    }
    code.push_str("];\nstatic STICKERS: &[&str] = &[\n");
    for name in fs::read_to_string("stickers.txt").unwrap().lines() {
        writeln!(code, "{name:?},").unwrap();
    }
    code.push_str("];\n");
    let out = env::var_os("OUT_DIR").unwrap();
    fs::write(Path::new(&out).join("icons.rs"), code).unwrap();
}
