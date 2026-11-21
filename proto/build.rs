//! Build script compiling `proto/v1/*.proto` with vendored `protoc` (`G2-D3`),
//! falling back to pre-generated `src/generated/chat.v1.rs` inside restricted sandboxes
//! (e.g., Windows `AppContainer` where 32-bit `protoc.exe` fails with `os error 623`).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const PROTO_FILES: &[&str] = &[
    "v1/common.proto",
    "v1/wire.proto",
    "v1/messaging.proto",
    "v1/signaling.proto",
];

const GENERATED_FALLBACK: &str = "src/generated/chat.v1.rs";

fn try_compile_with_vendored_protoc() -> Result<(), Box<dyn std::error::Error>> {
    let protoc_path = protoc_bin_vendored::protoc_bin_path()?;
    let mut config = prost_build::Config::new();
    config.protoc_executable(protoc_path);
    config.compile_protos(PROTO_FILES, &["."])?;
    Ok(())
}

#[allow(clippy::print_stdout)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    for proto in PROTO_FILES {
        println!("cargo:rerun-if-changed={proto}");
    }
    println!("cargo:rerun-if-changed={GENERATED_FALLBACK}");

    if let Err(compile_err) = try_compile_with_vendored_protoc() {
        let fallback_src = Path::new(GENERATED_FALLBACK);
        if !fallback_src.is_file() {
            return Err(compile_err);
        }
        let out_dir = env::var_os("OUT_DIR").ok_or("OUT_DIR environment variable not set")?;
        let dest = PathBuf::from(out_dir).join("chat.v1.rs");
        fs::copy(fallback_src, dest)?;
    }

    Ok(())
}
