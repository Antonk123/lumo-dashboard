use std::{env, fs, io::Write, path::Path};

fn main() {
    let dist = std::env::var("LUMO_DIST")
        .unwrap_or_else(|_| format!("{}/../web", env!("CARGO_MANIFEST_DIR")));
    println!("cargo:rustc-env=LUMO_DIST={dist}");
    println!("cargo:rerun-if-env-changed=LUMO_DIST");
    println!("cargo:rerun-if-changed={dist}");

    // Compress the large module once on the build host, outside the server's
    // memory limit and off the critical path of the first page load.
    if env::var("PROFILE").as_deref() == Ok("release") {
        let modules = fs::read_dir(Path::new(&dist).join("assets"))
            .expect("Run native/build.sh")
            .map(|entry| entry.unwrap().path())
            .filter(|p| p.extension().is_some_and(|ext| ext == "wasm"))
            .collect::<Vec<_>>();
        assert_eq!(modules.len(), 1, "Expected one WebAssembly module");
        let out = Path::new(&env::var("OUT_DIR").unwrap()).join("module.br");
        let mut writer = brotli::CompressorWriter::new(Vec::new(), 4096, 11, 22);
        writer.write_all(&fs::read(&modules[0]).unwrap()).unwrap();
        fs::write(out, writer.into_inner()).unwrap();
        println!("cargo:rustc-cfg=precompressed");
    }
    println!("cargo:rustc-check-cfg=cfg(precompressed)");
}
