#!/usr/bin/env bun

import { Script } from "@awsesh/script"
import { $ } from "bun"
import { copyFile, mkdir, mkdtemp, rename, rm } from "node:fs/promises"
import path from "node:path"
import { parseArgs } from "node:util"
import { buildRust, rustHost } from "./build-rust"
import { allTargets, targetName } from "./targets"

const directory = path.resolve(import.meta.dir, "..")
const distribution = path.join(directory, "dist")
const { values } = parseArgs({
  options: {
    native: { type: "boolean" },
    single: { type: "boolean" },
    baseline: { type: "boolean" },
    "skip-install": { type: "boolean" },
    target: { type: "string" },
    archive: { type: "boolean" },
  },
  args: process.argv.slice(2),
})
// The legacy publish script imports this module and archives the resulting binaries itself.
const forArchive = values.archive || !import.meta.main

const onHost = allTargets.filter((item) => item.os === process.platform && item.arch === process.arch)
const host = values.native && !values.target && !values.single ? await rustHost() : undefined
const candidates = values.target
  ? allTargets.filter((item) => targetName(item) === values.target)
  : values.single || host
    ? onHost.filter((item) => (values.baseline || item.avx2 !== false) && (!host || rustTarget(item) === host))
    : allTargets

if (values.target && values.single) throw new Error("Use either --target or --single")
if (!candidates.length) {
  throw new Error(`Unsupported terminal build target: ${values.target ?? host ?? `${process.platform}-${process.arch}`}`)
}
for (const item of candidates) {
  if (!onHost.includes(item)) {
    throw new Error(`${targetName(item)} requires a ${item.os}-${item.arch} builder; use the terminal-build workflow for the complete matrix`)
  }
}

if (!values["skip-install"]) {
  await $`bun install --frozen-lockfile --os="*" --cpu="*" --libc="*"`.cwd(directory)
}

function rustTarget(item: (typeof allTargets)[number]) {
  const arch = item.arch === "x64" ? "x86_64" : "aarch64"
  if (item.os === "linux") return `${arch}-unknown-linux-${item.abi ?? "gnu"}`
  if (item.os === "darwin") return `${arch}-apple-darwin`
  return `${arch}-pc-windows-msvc`
}

const binaries: Record<string, string> = {}
await mkdir(distribution, { recursive: true })
for (const item of candidates) {
  const name = targetName(item)
  console.log(`building ${name}`)
  const staging = await mkdtemp(path.join(distribution, `.${name}-`))
  try {
    const executable = item.os === "win32" ? "awsesh.exe" : "awsesh"
    const bin = path.join(staging, "bin")
    const binary = path.join(bin, executable)
    const compiled = await buildRust(rustTarget(item), {
      baseline: item.avx2 === false,
      archive: forArchive,
      environment: {
        ...process.env,
        AWSESH_VERSION: Script.version,
        AWSESH_CHANNEL: Script.channel,
      },
    })
    await mkdir(bin)
    await copyFile(compiled, binary)
    if (item.os === "darwin") {
      await $`codesign --force --sign - --identifier awsesh ${binary}`
    }

    await Bun.write(path.join(staging, "package.json"), JSON.stringify({
      name,
      version: Script.version,
      os: [item.os],
      cpu: [item.arch],
    }, null, 2))
    if (values.archive) {
      const archive = `${name}${item.os === "linux" ? ".tar.gz" : ".zip"}`
      const temporary = path.join(staging, archive)
      if (item.os === "linux") {
        await $`tar -czf ${temporary} ${executable}`.cwd(bin)
      } else if (item.os === "darwin") {
        await $`zip ${temporary} ${executable}`.cwd(bin)
      } else {
        await $`python -m zipfile -c ${temporary} ${executable}`.cwd(bin)
      }
      await rename(temporary, path.join(distribution, archive))
    }
    const destination = path.join(distribution, name)
    await rm(destination, { recursive: true, force: true })
    await rename(staging, destination)
    binaries[name] = Script.version
  } finally {
    await rm(staging, { recursive: true, force: true })
  }
}

export { binaries }
