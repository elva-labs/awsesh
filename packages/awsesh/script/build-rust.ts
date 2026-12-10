import { $ } from "bun"
import { createHash } from "node:crypto"
import { mkdir, mkdtemp, rename, rm, writeFile } from "node:fs/promises"
import path from "node:path"

const release = "0.9.17"
const root = path.resolve(import.meta.dir, "../../..")
const crate = path.join(root, "crates/sesh-cli")
const archives = new Map([
  ["aarch64-apple-darwin", ["darwin-arm64", "aabc662a451a102f143e726516de762c59f76625b5ca0bff530b31e30c49c5d9"]],
  ["x86_64-apple-darwin", ["darwin-x64", "27364fa2d8a8157d03e5e39ecf5878ccf4deb07769822431f9c2ed5178cd9e63"]],
  ["aarch64-unknown-linux-gnu", ["linux-arm64", "67849b3d9486bc63e0c9713cf1df270b9f4f907c11dffe5541dc4ccd0f94811b"]],
  ["x86_64-unknown-linux-gnu", ["linux-x64", "1b0b60821192abe843acba8559d453c62ddfbdf11680c2cbdf6d34290039fb19"]],
  ["aarch64-unknown-linux-musl", ["linux-arm64-musl", "60516000d133586318a06e31b87ce46f45a0d9766aed0966d445d928618a9722"]],
  ["x86_64-unknown-linux-musl", ["linux-x64-musl", "82db21eb5ee3acd8d0f39bcd159d6410e5b7a27fd016a2cf233f16ee2d0e4930"]],
  ["x86_64-pc-windows-msvc", ["windows-x64", "b8a641e9bcaba07156b724cb4ab78e4e5554a3bb1b020ec9fa0fd382b42c1426"]],
  ["aarch64-pc-windows-msvc", ["windows-arm64", "b98d7119867b7ff1c757a09ff247064f19dd2530c9b1ef9beee1cb95d24980b8"]],
])

export async function rustHost() {
  const host = /^host: (\S+)/m.exec(await $`rustc -vV`.text())?.[1]
  if (!host) throw new Error("Could not determine the Rust host target")
  return host
}

type BuildOptions = {
  baseline?: boolean
  archive?: boolean
  environment?: NodeJS.ProcessEnv
}

export async function buildRust(
  target: string,
  { baseline = false, archive: forArchive = false, environment = process.env }: BuildOptions = {},
) {
  const archive = archives.get(target)
  if (!archive || (baseline && !target.startsWith("x86_64-"))) {
    throw new Error(`Unsupported Rust terminal target: ${target}${baseline ? " (baseline)" : ""}`)
  }
  const [platform, expectedHash] = archive
  const linux = target.includes("-linux-")
  const armLinux = linux && target.startsWith("aarch64-")
  const musl = target.endsWith("-musl")
  const nativeLinux = process.platform === "linux" && process.arch === (armLinux ? "arm64" : "x64")
  const nativeGnu = linux && !musl && nativeLinux && !forArchive
  let linuxCompiler: string | undefined
  if (armLinux) {
    // The Rust aarch64 Linux targets require the linker's Cortex-A53 erratum fix.
    if (!nativeLinux) throw new Error(`Building ${target} requires an arm64 Linux builder`)
    linuxCompiler = musl ? "musl-gcc" : "gcc"
    if (!musl && forArchive && (await $`getconf GNU_LIBC_VERSION`.text()).trim() !== "glibc 2.17") {
      throw new Error("Archiving Linux arm64 GNU requires an arm64 glibc 2.17 build environment (see terminal-build.yml)")
    }
  } else if (nativeGnu) {
    linuxCompiler = "cc"
  } else if (linux && !Bun.which("zig")) {
    throw new Error(`Zig is required to build ${target} with the release Linux sysroot`)
  }
  if (linuxCompiler && !Bun.which(linuxCompiler)) throw new Error(`${linuxCompiler} is required to build ${target}`)

  const versionedArchive = `opentui-native-v${release}-${platform}.zip`
  const cache = path.resolve(environment.AWSESH_OPENTUI_CACHE ?? path.join(root, "target", "opentui", release))
  const cachePath = path.join(cache, versionedArchive)
  const cached = Bun.file(cachePath)
  await mkdir(cache, { recursive: true })
  const staging = await mkdtemp(path.join(cache, `${platform}-`))
  try {
    const alreadyCached = await cached.exists()
    let bytes: ArrayBuffer
    if (alreadyCached) {
      bytes = await cached.arrayBuffer()
    } else {
      const response = await fetch(`https://github.com/anomalyco/opentui/releases/download/v${release}/${versionedArchive}`)
      if (!response.ok) throw new Error(`Could not download ${versionedArchive}: HTTP ${response.status}`)
      bytes = await response.arrayBuffer()
    }
    if (createHash("sha256").update(new Uint8Array(bytes)).digest("hex") !== expectedHash) {
      throw new Error(`Incorrect SHA-256 for ${versionedArchive}; remove ${cachePath} before retrying`)
    }
    const archivePath = path.join(staging, versionedArchive)
    await Bun.write(archivePath, bytes)
    const python = process.platform === "win32" ? "python" : "python3"
    await $`${python} -m zipfile -e ${archivePath} ${staging}`
    if (!alreadyCached) await rename(archivePath, cachePath)

    const env: NodeJS.ProcessEnv = { ...environment, OPENTUI_LIB_DIR: staging }
    const flags: string[] = []
    if (target.startsWith("x86_64-")) {
      flags.push("-C", "target-cpu=x86-64")
      if (!baseline) flags.push("-C", "target-feature=+avx2")
    } else if (linux) {
      flags.push("-C", "target-cpu=generic")
    }
    if (target.endsWith("-apple-darwin")) env.MACOSX_DEPLOYMENT_TARGET = "13.0"
    if (linux) {
      const cargoTarget = target.replaceAll("-", "_")
      if (!linuxCompiler) {
        const zigTarget = target.replace("-unknown-", "-") + (musl ? "" : ".2.17")
        linuxCompiler = path.join(staging, "linker")
        const archiver = path.join(staging, "archiver")
        // cc-rs supplies its own --target; the sysroot selection must take precedence.
        await writeFile(linuxCompiler, `#!/bin/sh\nexec zig cc "$@" -target ${zigTarget}\n`, { mode: 0o755 })
        await writeFile(archiver, '#!/bin/sh\nexec zig ar "$@"\n', { mode: 0o755 })
        env[`AR_${cargoTarget}`] = archiver
      }
      // On x64 musl, use Rust's linker and startup objects together. Zig is only the C compiler.
      const rustLinker = musl && !armLinux ? "rust-lld" : linuxCompiler
      env[`CARGO_TARGET_${cargoTarget.toUpperCase()}_LINKER`] = rustLinker
      env[`CC_${cargoTarget}`] = linuxCompiler
      flags.push("-C", `linker-flavor=${rustLinker === "rust-lld" ? "ld.lld" : "gcc"}`)
      if (target === "x86_64-unknown-linux-gnu") flags.push("-C", "linker-features=-lld")
      if (musl) flags.push("-C", "link-self-contained=yes", "-C", "target-feature=+crt-static")
    }
    env.CARGO_ENCODED_RUSTFLAGS = flags.join("\x1f")

    let output = path.resolve(environment.CARGO_TARGET_DIR ?? path.join(crate, "target"))
    if (baseline) output = path.join(output, "baseline")
    await $`cargo build --locked --release --manifest-path ${path.join(crate, "Cargo.toml")} --target ${target} --target-dir ${output} --bin sesh`
      .cwd(root).env(env)
    const executable = target.endsWith("-windows-msvc") ? "sesh.exe" : "sesh"
    return path.join(output, target, "release", executable)
  } finally {
    await rm(staging, { recursive: true, force: true })
  }
}

if (import.meta.main) {
  const [requestedTarget, ...extra] = process.argv.slice(2)
  if (extra.length) throw new Error("Usage: bun run build:rust [rust-target]")
  await buildRust(requestedTarget ?? await rustHost())
}
