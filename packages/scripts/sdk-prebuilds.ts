import { $ } from "bun"
import { createHash } from "node:crypto"
import { copyFile, readdir, stat } from "node:fs/promises"
import path from "node:path"
import { prebuildName, prebuildTargets } from "../core/script/prebuilds"

const platforms = Object.values(prebuildTargets)
const artifactDirectories = platforms.map((platform) => `sdk-prebuild-${platform}`)
const archiveMembers = platforms.map((platform) => `package/prebuilds/${prebuildName(platform)}`)

export async function collectSdkPrebuilds(source: string, destination: string) {
  const entries = await readdir(source, { withFileTypes: true })
  if (entries.length !== artifactDirectories.length ||
    entries.some((entry) => !entry.isDirectory() || !artifactDirectories.includes(entry.name))) {
    throw new Error(`Expected exactly these SDK prebuild artifact directories in ${source}: ${artifactDirectories.join(", ")}`)
  }

  const digests: Record<string, string> = {}
  for (const platform of platforms) {
    const directory = path.join(source, `sdk-prebuild-${platform}`)
    const name = prebuildName(platform)
    const [entry, ...extra] = await readdir(directory, { withFileTypes: true })
    const file = path.join(directory, name)
    if (!entry?.isFile() || entry.name !== name || extra.length || (await stat(file)).size === 0) {
      throw new Error(`Expected exactly one nonempty SDK prebuild: ${file}`)
    }
    const collected = path.join(destination, name)
    await copyFile(file, collected)
    digests[`package/prebuilds/${name}`] = createHash("sha256").update(await Bun.file(collected).bytes()).digest("hex")
  }
  return digests
}

export async function validateSdkArchive(file: string, version: string, digests?: Record<string, string>) {
  const validation = String.raw`
import hashlib, json, sys, tarfile

file, version, expected_members, checksums = sys.argv[1:]
expected_members = set(json.loads(expected_members))
checksums = json.loads(checksums)

def require(condition, message):
    if not condition:
        raise ValueError(message)

with tarfile.open(file, "r:gz") as archive:
    members = archive.getmembers()
    names = [member.name for member in members]
    require(len(names) == len(set(names)), "Duplicate SDK archive paths")
    native_members = {
        member.name for member in members
        if member.name.endswith(".node") or member.name.startswith("package/prebuilds/")
    }
    require(native_members == expected_members, "SDK archive does not contain exactly the expected native prebuilds")
    for member in members:
        if member.name == "package/prebuilds":
            require(member.isdir(), "Invalid SDK prebuild directory")
    required = expected_members | {"package/package.json", "package/index.js", "package/index.d.ts"}
    for name in sorted(required):
        require(name in names, "Missing SDK archive member: " + name)
        member = archive.getmember(name)
        require(member.isfile() and member.size > 0, "Invalid SDK archive member: " + name)
        with archive.extractfile(member) as stream:
            if name in checksums:
                require(hashlib.sha256(stream.read()).hexdigest() == checksums[name], "Packaged SDK prebuild differs from the verified build: " + name)
            elif name == "package/package.json":
                package = json.load(stream)
                require(isinstance(package, dict) and package.get("name") == "@awsesh/core" and package.get("version") == version, "SDK package metadata mismatch")
            elif name not in expected_members:
                require(stream.read().strip(), "Empty SDK archive member: " + name)
`
  await $`python3 -c ${validation} ${file} ${version} ${JSON.stringify(archiveMembers)} ${JSON.stringify(digests ?? {})}`.quiet()
}
