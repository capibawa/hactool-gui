// Links the vendored hactool in; its `main` becomes `hactool_main`.

use std::path::Path;

fn c_files(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e} (run `git submodule update --init`)", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "c"))
        .collect();
    files.sort();
    files
}

fn main() {
    let root = Path::new("vendor/hactool");
    let mbedtls = root.join("mbedtls");
    println!("cargo:rerun-if-changed=vendor/hactool");
    println!("cargo:rerun-if-changed=compat");

    cc::Build::new()
        .files(c_files(&mbedtls.join("library")))
        .include(mbedtls.join("include"))
        .warnings(false)
        .compile("mbedtls");

    // MSVC lacks VLAs.
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let vla = "init_info[ivfc->num_levels]";
    let save = std::fs::read_to_string(root.join("save.c")).unwrap();
    assert!(
        save.contains(vla),
        "save.c changed upstream; update the VLA patch"
    );
    let patched_save = out.join("save.c");
    std::fs::write(
        &patched_save,
        save.replace(vla, "init_info[IVFC_MAX_LEVEL]"),
    )
    .unwrap();

    let mut sources = c_files(root);
    sources.retain(|p| p.file_name().unwrap() != "save.c");
    sources.push(patched_save);
    sources.push("compat/stdout.c".into());

    let mut hactool = cc::Build::new();
    hactool
        .files(sources)
        .include(root)
        .include(mbedtls.join("include"))
        .define("main", "hactool_main")
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .define("_FILE_OFFSET_BITS", "64")
        .warnings(false);
    if hactool.get_compiler().is_like_msvc() {
        hactool.include("compat");
    } else {
        // Mirrors upstream's Makefile.
        hactool
            .std("gnu11")
            .define("_BSD_SOURCE", None)
            .define("_POSIX_SOURCE", None)
            .define("_POSIX_C_SOURCE", "200112L")
            .define("_DEFAULT_SOURCE", None)
            .define("__USE_MINGW_ANSI_STDIO", "1");
    }
    hactool.compile("hactool");
}
