import { $ } from "bun"
import { mkdir, mkdtemp, readdir, rm, stat } from "node:fs/promises"
import { tmpdir } from "node:os"
import path from "node:path"
import { allTargets, targetName } from "../awsesh/script/targets"
import { desktopArchive, requireRepository, root, sdkArchive, validateTag } from "./release"
import { collectSdkPrebuilds, validateSdkArchive } from "./sdk-prebuilds"

requireRepository()
process.chdir(root)
const { tag } = await validateTag()
const terminalDirectory = path.join(root, "dist", "terminal-release")
const terminalArchives = allTargets.map((target) => `${targetName(target)}.${target.os === "linux" ? "tar.gz" : "zip"}`)
const terminalEntries = await readdir(terminalDirectory, { withFileTypes: true })
if (terminalEntries.length !== terminalArchives.length ||
  terminalEntries.some((entry) => !entry.isFile() || !terminalArchives.includes(entry.name))) {
  throw new Error(`Expected exactly these Rust CLI archives in ${terminalDirectory}: ${terminalArchives.join(", ")}`)
}
for (const name of terminalArchives) {
  if ((await stat(path.join(terminalDirectory, name))).size === 0) throw new Error(`Empty Rust CLI archive: ${name}`)
}

const prebuildDirectory = await mkdtemp(path.join(tmpdir(), "awsesh-sdk-prebuilds-"))
try {
  const digests = await collectSdkPrebuilds(path.join(root, "dist", "sdk-prebuilds"), prebuildDirectory)

  await $`bun run packages/desktop/script/release.ts`
  process.env.AWSESH_CORE_PREBUILDS = prebuildDirectory
  await import("../core/script/build.ts")

  await $`npm pack --ignore-scripts --pack-destination ${prebuildDirectory}`.cwd(path.join(root, "packages/core/dist"))
  const packageArchive = path.join(prebuildDirectory, sdkArchive)
  await validateSdkArchive(packageArchive, tag.slice(1), digests)

  const directory = path.join(root, "dist", "release-build")
  await mkdir(directory, { recursive: true })
  await Bun.write(path.join(directory, sdkArchive), Bun.file(packageArchive))
  await Bun.write(path.join(directory, desktopArchive), Bun.file(path.join(root, "packages/desktop/dist", desktopArchive)))
  for (const name of terminalArchives) {
    await Bun.write(path.join(directory, name), Bun.file(path.join(terminalDirectory, name)))
  }
} finally {
  await rm(prebuildDirectory, { recursive: true, force: true })
}
