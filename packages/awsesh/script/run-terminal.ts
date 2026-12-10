#!/usr/bin/env bun
import { readFile } from "node:fs/promises"
import path from "node:path"
import { allTargets, targetName } from "./targets"

async function usesMusl() {
  if (process.platform !== "linux") return false
  try {
    const mappings = await readFile("/proc/self/maps", "utf8")
    return /\/(?:ld-musl-|libc\.musl-)[^/\s]+\.so(?:\.\d+)?(?:\s|$)/.test(mappings)
  } catch {
    const report: unknown = process.report?.getReport()
    if (report && typeof report === "object" && "header" in report && report.header &&
      typeof report.header === "object" && "glibcVersionRuntime" in report.header &&
      typeof report.header.glibcVersionRuntime === "string") return false
    throw new Error("Cannot identify the Linux C library. Launch the binary for your platform directly.")
  }
}

const musl = await usesMusl()
const candidates = allTargets.filter((target) =>
  target.os === process.platform && target.arch === process.arch && (target.abi === "musl") === musl,
)
// Prefer the baseline build when both are installed: it does not require AVX2.
candidates.sort((left, right) => Number(right.avx2 === false) - Number(left.avx2 === false))
const filename = process.platform === "win32" ? "awsesh.exe" : "awsesh"
let executable: string | undefined
for (const target of candidates) {
  const file = path.resolve(import.meta.dir, "../dist", targetName(target), "bin", filename)
  if (await Bun.file(file).exists()) {
    executable = file
    break
  }
}
if (!executable) {
  console.error(candidates.length
    ? "The Rust terminal is not built. Run `bun run build` in the repository root."
    : `Unsupported terminal platform: ${process.platform}-${process.arch}`)
  process.exit(1)
}

const command = [executable, ...process.argv.slice(2)]
if (process.platform !== "win32" && process.execve) process.execve(executable, command, process.env)
const child = Bun.spawn(command, { stdin: "inherit", stdout: "inherit", stderr: "inherit" })
process.exit(await child.exited)
