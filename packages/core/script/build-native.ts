#!/usr/bin/env bun
import { $ } from "bun"
import { copyFile, mkdir } from "node:fs/promises"
import path from "node:path"
import { fileURLToPath } from "node:url"
import { prebuildName, prebuildTargets } from "./prebuilds"

const [triple, destination, ...extra] = process.argv.slice(2)
const target = Object.entries(prebuildTargets).find(([name]) => name === triple)?.[1]
if (!target || !destination || extra.length) {
  throw new Error(`Usage: bun run build:native <rust-target> <prebuild-directory>\nTargets: ${Object.keys(prebuildTargets).join(", ")}`)
}

const crateDir = fileURLToPath(new URL("../../../crates/sesh-node/", import.meta.url))
const manifest = path.join(crateDir, "Cargo.toml")
const targetDir = path.join(crateDir, "target")
const library = target.startsWith("win32") ? "sesh_node.dll"
  : target.startsWith("darwin") ? "libsesh_node.dylib"
  : "libsesh_node.so"

await $`cargo build --locked --manifest-path ${manifest} --release --target ${triple} --target-dir ${targetDir}`
await mkdir(destination, { recursive: true })
await copyFile(path.join(targetDir, triple, "release", library), path.join(destination, prebuildName(target)))
