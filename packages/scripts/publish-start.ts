#!/usr/bin/env bun

import { $ } from "bun"
import { Script } from "@awsesh/script"
import path from "node:path"
import { mkdtemp, rm } from "node:fs/promises"
import { tmpdir } from "node:os"
import { artifacts, digest, downloadArtifacts, getRelease, repository, requireRepository, root,
  uploadedAssetsMatch, validateArtifacts, validateTag } from "./release"

requireRepository()
process.chdir(root)
const candidate = await validateTag()
const release = await getRelease(candidate.tag)

if (release && (release.commit !== candidate.commit || release.prerelease !== Script.preview)) {
  throw new Error("Existing candidate source or channel differs; do not move release tags")
}
async function verifyStagedArtifacts() {
  const directory = await mkdtemp(path.join(tmpdir(), "awsesh-release-verification-"))
  try {
    await downloadArtifacts(candidate.tag, candidate.commit, directory)
  } finally {
    await rm(directory, { recursive: true, force: true })
  }
}

if (release && (!release.draft || release.assets.some((asset) => asset.name === "SHA256SUMS"))) {
  await verifyStagedArtifacts()
  console.log(`${candidate.tag} is already staged; artifacts were verified without overwriting them.`)
  process.exit(0)
}

const directory = path.join(root, "dist", candidate.tag)
await $`mkdir -p ${directory}`
for (const name of artifacts.filter((name) => name !== "release.json")) {
  await Bun.write(path.join(directory, name), Bun.file(path.join(root, "dist", "release-build", name)))
}
await Bun.write(path.join(directory, "release.json"), JSON.stringify({ ...candidate, version: Script.version, channel: Script.channel }, null, 2) + "\n")
const checksums = new Map(await Promise.all(artifacts.map(async (name): Promise<[string, string]> =>
  [name, await digest(path.join(directory, name))],
)))
const manifest = [...checksums].map(([name, hash]) => `${hash}  ${name}\n`).join("")
await Bun.write(path.join(directory, "SHA256SUMS"), manifest)
await validateArtifacts(directory, candidate.tag, candidate.commit)

if (!release) {
  const notes = process.env.RELEASE_NOTES
  if (!notes?.trim()) throw new Error("Release Drafter notes are required")
  const file = path.join(directory, "notes.md")
  await Bun.write(file, `${notes}\n\nSource commit: ${candidate.commit}\n`)
  const flags = Script.preview ? ["--prerelease"] : []
  await $`gh release create ${candidate.tag} --repo ${repository} --verify-tag --target ${candidate.commit} --draft --title ${candidate.tag} --notes-file ${file} ${flags}`
}

const current = await getRelease(candidate.tag)
if (!current?.draft || current.commit !== candidate.commit || current.prerelease !== Script.preview
  || current.assets.some((asset) => !checksums.has(asset.name))) {
  throw new Error("Candidate changed during staging")
}
const uploadFlags = current.assets.length ? ["--clobber"] : []
await $`gh release upload ${candidate.tag} --repo ${repository} ${uploadFlags} ${artifacts.map((name) => path.join(directory, name))}`
const uploaded = await getRelease(candidate.tag)
if (!uploaded?.draft || uploaded.commit !== candidate.commit || uploaded.prerelease !== Script.preview
  || !uploadedAssetsMatch(uploaded.assets, checksums)) {
  throw new Error("Uploaded candidate assets do not match the verified build; the draft remains unfrozen")
}
await $`gh release upload ${candidate.tag} --repo ${repository} ${path.join(directory, "SHA256SUMS")}`
await verifyStagedArtifacts()
console.log(`${candidate.tag} is staged. Review its notes and artifacts before publishing.`)
