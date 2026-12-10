use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

// Keep the notices inventory and source reference aligned with the pinned OpenTUI release.
const OPENTUI_VERSION: &str = "0.9.17";
const REQUIRED_NOTICES: &[&str] = &[
    "AUTHORS-LIBWEBP",
    "FFMPEG-SOURCE.md",
    "LICENSE",
    "LICENSE-FFMPEG",
    "LICENSE-GDTOA",
    "LICENSE-GHOSTTY",
    "LICENSE-LCMS2",
    "LICENSE-LIBWEBP",
    "LICENSE-LLVM",
    "LICENSE-MINGW-W64",
    "LICENSE-STB",
    "LICENSE-WUFFS",
    "LICENSE-YOGA",
    "LICENSE-ZIG",
    "LICENSE-ZLIB",
    "PATENTS-LIBWEBP",
];

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-env-changed=OPENTUI_LIB_DIR");
    println!("cargo:rerun-if-changed=../../LICENSE");
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    let mut notices = Vec::new();
    writeln!(
        notices,
        "Sesh {} — license notices",
        env!("CARGO_PKG_VERSION")
    )?;
    append_notice(&mut notices, Path::new("../../LICENSE"), "Sesh", "LICENSE")?;
    if let Some(directory) = env::var_os("OPENTUI_LIB_DIR") {
        append_native_notices(&mut notices, Path::new(&directory))?;
    } else {
        writeln!(
            notices,
            "\nOpenTUI native notices are unavailable in this development check \
             (OPENTUI_LIB_DIR was not set)."
        )?;
    }
    fs::write(output.join("licenses.txt"), notices)
}

fn append_native_notices(output: &mut Vec<u8>, directory: &Path) -> io::Result<()> {
    if directory.as_os_str().is_empty() {
        return Err(io::Error::other("OPENTUI_LIB_DIR is empty"));
    }
    println!("cargo:rerun-if-changed={}", directory.display());
    let mut names = fs::read_dir(directory)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<io::Result<Vec<_>>>()?;
    for required in REQUIRED_NOTICES {
        if !names.iter().any(|name| name == *required) {
            return Err(io::Error::other(format!(
                "missing required OpenTUI notice: {}",
                directory.join(required).display()
            )));
        }
    }

    writeln!(
        output,
        "\nOpenTUI {OPENTUI_VERSION} — native library notices (including FFmpeg)"
    )?;
    names.sort_unstable();
    for name in names {
        let Some(name) = name.to_str() else { continue };
        if name.starts_with("LICENSE")
            || name.starts_with("AUTHORS")
            || name.starts_with("PATENTS")
            || name == "FFMPEG-SOURCE.md"
        {
            append_notice(output, &directory.join(name), "OpenTUI", name)?;
        }
    }
    append_relinking(output, directory)
}

fn append_notice(output: &mut Vec<u8>, path: &Path, component: &str, name: &str) -> io::Result<()> {
    let contents = fs::read_to_string(path)
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))?;
    if contents.trim().is_empty() {
        return Err(io::Error::other(format!(
            "empty notice: {}",
            path.display()
        )));
    }
    writeln!(output, "\n--- {component}: {name} ---")?;
    output.write_all(contents.as_bytes())?;
    writeln!(output)
}

fn append_relinking(output: &mut Vec<u8>, directory: &Path) -> io::Result<()> {
    let target = env::var("TARGET").expect("Cargo sets TARGET");
    let library = if target.ends_with("-windows-msvc") {
        "opentui-static.lib"
    } else if target.contains("-windows-") {
        "opentui.dll"
    } else {
        "libopentui.a"
    };
    let path = directory.join(library);
    let mut digest = Sha256::new();
    io::copy(&mut File::open(&path)?, &mut digest)?;
    let hash = digest.finalize();
    writeln!(
        output,
        "\n--- Rebuilding and relinking ---
Sesh source: https://github.com/elva-labs/awsesh (crates/sesh-cli)
OpenTUI source: https://github.com/anomalyco/opentui/tree/v{OPENTUI_VERSION}
OpenTUI release archives: https://github.com/anomalyco/opentui/releases/tag/v{OPENTUI_VERSION}
Rust target: {target}
Native library: {library}
Native library SHA-256: {hash:x}

Use the Sesh source revision for this build and the OpenTUI source above. The
embedded FFMPEG-SOURCE.md identifies the FFmpeg source version, download and
SHA-256 and describes how to build a replacement. In the OpenTUI source, see
packages/native/scripts/build-ffmpeg.ts, packages/native/src/vendor/ffmpeg/README.md
and packages/native/README.md. Rebuild OpenTUI for the target with the replacement
FFmpeg, keeping the matching C header, native library and notices together. Point
OPENTUI_LIB_DIR at that directory. Use the original build's linker and target
settings (see packages/awsesh/script/build-rust.ts in Sesh), then run from the
Sesh repository root:

  cargo build --locked --release --manifest-path crates/sesh-cli/Cargo.toml --target {target} --bin sesh"
    )
}
