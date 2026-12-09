import { readFileSync } from "node:fs"
import { createRequire } from "node:module"
import { fileURLToPath } from "node:url"

let addon: unknown

function linuxLibc() {
  try {
    // Both runtimes expose the loaded musl interpreter in their memory map.
    const mappings = readFileSync("/proc/self/maps", "utf8")
    return /\/(?:ld-musl-|libc\.musl-)[^/\s]+\.so(?:\.\d+)?(?:\s|$)/.test(mappings) ? "musl" : "gnu"
  } catch (cause) {
    const report: unknown = process.report?.getReport()
    if (report && typeof report === "object" && "header" in report
      && report.header && typeof report.header === "object" && "glibcVersionRuntime" in report.header
      && typeof report.header.glibcVersionRuntime === "string") {
      return "gnu"
    }
    throw cause
  }
}

export function loadNativeFunction(name: string, operation: string): (...args: unknown[]) => unknown {
  let target = `${process.platform}-${process.arch}`
  try {
    if (process.platform === "linux") target = `${target}-${linuxLibc()}`
    if (addon === undefined) {
      const binary = new URL(`./prebuilds/sesh-node-${target}.node`, import.meta.url)
      addon = createRequire(import.meta.url)(fileURLToPath(binary))
    }
    const binding: unknown = addon && typeof addon === "object" ? Reflect.get(addon, name) : undefined
    if (typeof binding !== "function") throw new Error(`The addon does not export ${name}`)
    return (...args) => binding(...args)
  } catch (cause) {
    throw new Error(`@awsesh/core could not load its native ${operation} addon for ${target}`, { cause })
  }
}

export async function nativeJson<T>(name: string, operation: string, ...args: unknown[]): Promise<T> {
  const result = await loadNativeFunction(name, operation)(...args)
  return parseNativeJson(result, operation)
}

export function parseNativeJson<T>(result: unknown, operation: string): T {
  if (typeof result !== "string") throw new Error(`Invalid native ${operation} response`)
  return JSON.parse(result)
}

export async function optional<T>(value: Promise<T | null>): Promise<T | undefined> {
  return (await value) ?? undefined
}
