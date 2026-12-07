#!/usr/bin/env bun
import { Installation } from "./installation"

const args = process.argv.slice(2)
if (args.length === 1 && (args[0] === "--version" || args[0] === "-v")) {
  console.log(Installation.VERSION)
} else {
  await import("./cli")
}
