#!/usr/bin/env bun
import { $ } from "bun"
import { Script, releaseMetadata } from "@awsesh/script"
import { mkdtemp, rm } from "node:fs/promises"
import { tmpdir } from "node:os"
import path from "node:path"
import { desktopArchive, digest, getRelease, requireRepository } from "../../scripts/release"

const version = Script.version

function getTapToken(): string {
  const token = process.env.TAP_GITHUB_TOKEN?.trim()
  if (!token) {
    throw new Error("TAP_GITHUB_TOKEN is required to update homebrew-elva")
  }
  return token
}

async function updateHomebrewTap() {
  requireRepository()
  const directory = process.env.AWSESH_ARTIFACTS
  if (!directory) throw new Error("Verified staged artifacts are required")
  const release = await getRelease(`v${version}`)
  if (!release || release.draft) throw new Error("GitHub assets must be public before updating Homebrew")
  // Homebrew supports x86-64 Linux hosts without AVX2.
  const linuxX64Archive = "awsesh-linux-x64-baseline.tar.gz"
  const macX64Archive = "awsesh-darwin-x64-baseline.zip"
  const arm64Sha = await digest(path.join(directory, "awsesh-linux-arm64.tar.gz"))
  const linuxX64Sha = await digest(path.join(directory, linuxX64Archive))
  const macX64Sha = await digest(path.join(directory, macX64Archive))
  const macArm64Sha = await digest(path.join(directory, "awsesh-darwin-arm64.zip"))

  const channel = Script.channel
  const formulaName = Script.preview ? "awsesh-beta" : "awsesh"
  const className = Script.preview ? "AwseshBeta" : "Awsesh"
  const channelDesc = channel === "latest" ? "" : ` (${channel})`

  const homebrewFormula = [
    "# typed: false",
    "# frozen_string_literal: true",
    "",
    `class ${className} < Formula`,
    `  desc "AWS SSO session manager CLI${channelDesc}"`,
    '  homepage "https://github.com/elva-labs/awsesh"',
    '  license "MIT"',
    `  version "${version}"`,
    "",
    "  on_macos do",
    "    if Hardware::CPU.intel?",
    `      url "https://github.com/elva-labs/awsesh/releases/download/v${version}/${macX64Archive}"`,
    `      sha256 "${macX64Sha}"`,
    "",
    "      def install",
    '        bin.install "awsesh"',
    '        bin.install_symlink "awsesh" => "sesh"',
    "      end",
    "    end",
    "    if Hardware::CPU.arm?",
    `      url "https://github.com/elva-labs/awsesh/releases/download/v${version}/awsesh-darwin-arm64.zip"`,
    `      sha256 "${macArm64Sha}"`,
    "",
    "      def install",
    '        bin.install "awsesh"',
    '        bin.install_symlink "awsesh" => "sesh"',
    "      end",
    "    end",
    "  end",
    "",
    "  on_linux do",
    "    if Hardware::CPU.intel? and Hardware::CPU.is_64_bit?",
    `      url "https://github.com/elva-labs/awsesh/releases/download/v${version}/${linuxX64Archive}"`,
    `      sha256 "${linuxX64Sha}"`,
    "      def install",
    '        bin.install "awsesh"',
    '        bin.install_symlink "awsesh" => "sesh"',
    "      end",
    "    end",
    "    if Hardware::CPU.arm? and Hardware::CPU.is_64_bit?",
    `      url "https://github.com/elva-labs/awsesh/releases/download/v${version}/awsesh-linux-arm64.tar.gz"`,
    `      sha256 "${arm64Sha}"`,
    "      def install",
    '        bin.install "awsesh"',
    '        bin.install_symlink "awsesh" => "sesh"',
    "      end",
    "    end",
    "  end",
    "",
    "  test do",
    '    system "#{bin}/awsesh", "--version"',
    "  end",
    "end",
    "",
  ].join("\n")

  const entries = [{
    name: formulaName,
    file: `Formula/${formulaName}.rb`,
    contents: homebrewFormula,
    checksums: [arm64Sha, linuxX64Sha, macX64Sha, macArm64Sha],
  }]
  if (!Script.preview) {
    const desktopSha = await digest(path.join(directory, desktopArchive))
    entries.push({
      name: "awsesh-desktop",
      file: "Casks/awsesh-desktop.rb",
      checksums: [desktopSha],
      contents: [
        'cask "awsesh-desktop" do',
        `  version "${version}"`,
        `  sha256 "${desktopSha}"`,
        "",
        '  url "https://github.com/elva-labs/awsesh/releases/download/v#{version}/awsesh-desktop-darwin-arm64.zip"',
        '  name "Sesh"',
        '  desc "AWS SSO session manager"',
        '  homepage "https://github.com/elva-labs/awsesh"',
        "",
        "  livecheck do",
        "    url :url",
        "    strategy :github_latest",
        "  end",
        "",
        "  auto_updates true",
        "  depends_on arch: :arm64",
        "  depends_on macos: :ventura",
        "",
        '  app "Sesh.app"',
        "end",
        "",
      ].join("\n"),
    })
  }

  const tap = await mkdtemp(path.join(tmpdir(), "awsesh-homebrew-"))
  try {
    const tapToken = getTapToken()
    const tapEnv = { ...process.env, GH_TOKEN: tapToken }
    const authentication = ["-c", "credential.helper=", "-c", "credential.helper=!gh auth git-credential"]
    await $`git ${authentication} clone https://github.com/elva-labs/homebrew-elva.git ${tap}`.env(tapEnv)
    const changes: string[] = []
    for (const entry of entries) {
      const file = Bun.file(path.join(tap, entry.file))
      const previous = await file.exists() ? await file.text() : ""
      if (previous) {
        const match = /^\s*version "([^"]+)"/m.exec(previous)
        if (!match) throw new Error(`Homebrew ${entry.name} has no explicit version`)
        releaseMetadata(match[1], channel)
        if (Bun.semver.order(match[1], version) > 0) {
          console.log(`Not moving Homebrew ${entry.name} backwards from ${match[1]}`)
          continue
        }
        if (match[1] === version) {
          if (!entry.checksums.every((checksum) => previous.includes(`sha256 "${checksum}"`))) {
            throw new Error(`Existing Homebrew ${entry.name} version has different artifact checksums`)
          }
          console.log(`Homebrew ${entry.name} is already at ${version}`)
          continue
        }
      }
      await file.write(entry.contents)
      changes.push(entry.file)
    }
    if (!changes.length) return
    await $`git add ${changes}`.cwd(tap)
    await $`git -c user.name=elva-bot -c user.email=gh-bot@elva-group.com commit -m ${`chore(${formulaName}): release v${version}`}`.cwd(tap)
    await $`git ${authentication} push`.cwd(tap).env(tapEnv)
    console.log(`Updated Homebrew entries: ${changes.join(", ")}`)
  } finally {
    await rm(tap, { recursive: true, force: true })
  }
}

await updateHomebrewTap()
