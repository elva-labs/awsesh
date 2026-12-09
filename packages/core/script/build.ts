#!/usr/bin/env bun
import { $ } from "bun"
import { Script } from "@awsesh/script"
import { copyFile, mkdir, readdir, realpath, stat } from "node:fs/promises"
import { fileURLToPath } from "node:url"
import path from "node:path"
import { prebuildName, prebuildTargets } from "./prebuilds"

const dir = await realpath(fileURLToPath(new URL("..", import.meta.url)))
const prebuildDirectory = process.env.AWSESH_CORE_PREBUILDS
const prebuildSource = prebuildDirectory ? await realpath(prebuildDirectory) : undefined
process.chdir(dir)

const distDir = path.join(dir, "dist")
const prebuilds: { name: string; source: string }[] = []
if (prebuildSource) {
  const fromDist = path.relative(distDir, prebuildSource)
  if (!fromDist || (!path.isAbsolute(fromDist) && fromDist !== ".." && !fromDist.startsWith(`..${path.sep}`))) {
    throw new Error("SDK prebuilds must be staged outside dist")
  }
  const allowed = new Set(Object.values(prebuildTargets).map(prebuildName))
  for (const entry of await readdir(prebuildSource, { withFileTypes: true })) {
    if (!entry.name.endsWith(".node")) continue
    const source = path.join(prebuildSource, entry.name)
    if (!allowed.has(entry.name) || !entry.isFile() || (await stat(source)).size === 0) {
      throw new Error(`Invalid SDK prebuild: ${source}`)
    }
    prebuilds.push({ name: entry.name, source })
  }
  if (!prebuilds.length) throw new Error(`No SDK prebuilds found in ${prebuildSource}`)
}

await $`rm -rf ${distDir}`
await $`mkdir -p ${distDir}`

const pkg = await Bun.file(path.join(dir, "package.json")).json()

const distPkg = {
  name: pkg.name,
  version: Script.version,
  description: pkg.description,
  type: "module",
  engines: pkg.engines,
  main: "./index.js",
  types: "./index.d.ts",
  exports: {
    ".": {
      types: "./index.d.ts",
      import: "./index.js",
    },
  },
  dependencies: pkg.dependencies,
  peerDependencies: pkg.peerDependencies,
  license: "MIT",
  repository: {
    type: "git",
    url: "git+https://github.com/elva-labs/awsesh.git",
  },
}

await Bun.file(path.join(distDir, "package.json")).write(JSON.stringify(distPkg, null, 2))
await copyFile(path.join(dir, "README.md"), path.join(distDir, "README.md"))

await $`bun build ./src/index.ts --outdir ${distDir} --target node --format esm --external @aws-sdk/client-sso --external @aws-sdk/client-sso-oidc`

await $`bun run tsc --project tsconfig.build.json --emitDeclarationOnly --outDir ${distDir}`

if (prebuilds.length) {
  const destination = path.join(distDir, "prebuilds")
  await mkdir(destination, { recursive: true })
  await Promise.all(prebuilds.map(({ name, source }) => copyFile(source, path.join(destination, name))))
}
