// Links the vendored hactool in; its `main` becomes `hactool_main`.

use std::path::{Path, PathBuf};

fn c_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e} (run `git submodule update --init`)", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "c"))
        .collect();
    files.sort();
    files
}

const FILL: &str = "memset(buf, 0xCC, read_size); /* Debug in case I fuck this up somehow... */";

/// Copies `file` into `out` with `edits` applied, failing loudly if upstream changed.
fn patch(root: &Path, out: &Path, file: &str, edits: &[(&str, &str)]) -> PathBuf {
    let mut text = std::fs::read_to_string(root.join(file)).unwrap();
    for (from, to) in edits {
        assert!(
            text.matches(from).count() == 1,
            "{file} changed upstream; update the patch for `{from}`"
        );
        text = text.replace(from, to);
    }
    let path = out.join(file);
    std::fs::write(&path, text).unwrap();
    path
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

    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let patched = [
        // MSVC lacks VLAs.
        patch(
            root,
            &out,
            "save.c",
            &[("init_info[ivfc->num_levels]", "init_info[IVFC_MAX_LEVEL]")],
        ),
        // Drop a debug fill of each 4 MB copy buffer: it cost a 4 MB write per extracted file,
        // and the buffer is always read into before it's written out. nax0.c keeps its fill,
        // as it decrypts past what it read.
        patch(root, &out, "utils.c", &[(FILL, "")]),
        patch(
            root,
            &out,
            "nca.c",
            &[
                (&format!("\n{:20}{FILL}", ""), "\n"),
                (&format!("\n{:4}{FILL}", ""), "\n"),
            ],
        ),
        // Open the input with wide, long-path-capable APIs; see compat/io.c.
        patch(
            root,
            &out,
            "main.c",
            &[
                (
                    "int main(int argc, char **argv) {",
                    "FILE *hactool_open_input(const char *path);\n\nint main(int argc, char **argv) {",
                ),
                (
                    "fopen(input_name, \"rb\")",
                    "hactool_open_input(input_name)",
                ),
            ],
        ),
    ];

    let mut sources = c_files(root);
    // Replaced by src/crypto, which uses hardware AES and SHA-256 on every platform.
    let replaced = ["aes.c", "sha.c"];
    sources.retain(|p| {
        let name = p.file_name().unwrap();
        !replaced.iter().any(|r| name == *r) && !patched.iter().any(|q| q.file_name() == Some(name))
    });
    sources.extend(patched);
    sources.push("compat/io.c".into());
    sources.push("compat/crypto.c".into());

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
