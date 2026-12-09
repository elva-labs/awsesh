import { expect, test } from "bun:test"
import { createHash } from "node:crypto"
import { chmod, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises"
import { tmpdir } from "node:os"
import path from "node:path"
import { checkUpdate, compareVersions, confirmLaunch, desktopAsset, downloadRelease, installUpdate, launchMarker, macosSwap } from "./update"

function fakeFetch(routes: Record<string, () => Response>) {
  const requested: string[] = []
  const fetcher = (async (input: string | URL | Request) => {
    const url = String(input)
    requested.push(url)
    const route = routes[url]
    return route ? route() : new Response("missing", { status: 404 })
  }) as typeof fetch
  return { fetcher, requested }
}

const latest = "https://github.com/elva-labs/awsesh/releases/latest/download/release.json"
const releases = "https://api.github.com/repos/elva-labs/awsesh/releases?per_page=30"
const mac = { platform: "darwin" as const, arch: "arm64" }

test("versions order stable releases after their betas", () => {
  expect(compareVersions("1.6.1", "1.6.0")).toBe(1)
  expect(compareVersions("1.6.0", "1.10.0")).toBe(-1)
  expect(compareVersions("1.7.0-beta.2", "1.7.0-beta.10")).toBe(-1)
  expect(compareVersions("1.7.0", "1.7.0-beta.3")).toBe(1)
  expect(compareVersions("2.0.0", "2.0.0")).toBe(0)
  expect(() => compareVersions("1.0", "1.0.0")).toThrow("Invalid version")
})

test("only packaged desktop platforms have an update asset", () => {
  expect(desktopAsset("darwin", "arm64")).toBe("awsesh-desktop-darwin-arm64.zip")
  expect(desktopAsset("win32", "x64")).toBe("awsesh-desktop-win32-x64.zip")
  expect(desktopAsset("darwin", "x64")).toBeUndefined()
  expect(desktopAsset("linux", "x64")).toBeUndefined()
})

test("stable builds compare against the latest release without the API", async () => {
  const { fetcher, requested } = fakeFetch({
    [latest]: () => Response.json({ tag: "v1.6.1", commit: "abc", version: "1.6.1", channel: "latest" }),
  })
  expect(await checkUpdate({ version: "1.6.0" }, { ...mac, fetch: fetcher })).toEqual({
    supported: true, available: true, version: "1.6.1", url: "https://github.com/elva-labs/awsesh/releases/tag/v1.6.1", command: null,
  })
  expect(await checkUpdate({ version: "1.6.1" }, { ...mac, fetch: fetcher })).toMatchObject({ available: false, version: "1.6.1" })
  expect(requested.every((url) => url === latest)).toBe(true)
})

test("unsupported platforms skip the network", async () => {
  const { fetcher, requested } = fakeFetch({})
  expect(await checkUpdate({ version: "1.6.0" }, { platform: "linux", arch: "x64", fetch: fetcher }))
    .toEqual({ supported: false, available: false, version: null, url: null, command: null })
  expect(requested).toEqual([])
})

test("Scoop installs are told to update through Scoop", async () => {
  const root = await mkdtemp(path.join(tmpdir(), "sesh-scoop-test-"))
  const { fetcher } = fakeFetch({
    [latest]: () => Response.json({ tag: "v1.6.1", commit: "abc", version: "1.6.1", channel: "latest" }),
  })
  const windows = { platform: "win32" as const, arch: "x64", fetch: fetcher, executable: path.join(root, "awsesh-sdk.exe") }
  try {
    expect(await checkUpdate({ version: "1.6.0" }, windows)).toMatchObject({ available: true, command: null })
    for (const prefix of ["scoop-", ""]) {
      await writeFile(path.join(root, `${prefix}manifest.json`), "{}")
      await writeFile(path.join(root, `${prefix}install.json`), "{}")
      expect(await checkUpdate({ version: "1.6.0" }, windows)).toMatchObject({ available: true, command: "scoop update awsesh-desktop" })
      await rm(path.join(root, `${prefix}manifest.json`))
      await rm(path.join(root, `${prefix}install.json`))
    }
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})

test("beta builds pick the newest published release that ships the asset", async () => {
  const assets = (...names: string[]) => names.map((name) => ({ name }))
  const complete = assets("awsesh-desktop-darwin-arm64.zip", "SHA256SUMS")
  const { fetcher } = fakeFetch({
    [releases]: () => Response.json([
      { tag_name: "v1.8.0-beta.1", draft: true, prerelease: true, assets: complete },
      { tag_name: "v1.7.0-beta.3", draft: false, prerelease: true, assets: assets("awsesh-desktop-win32-x64.zip", "SHA256SUMS") },
      { tag_name: "v1.7.0-beta.2", draft: false, prerelease: true, assets: complete },
      { tag_name: "v1.6.1", draft: false, prerelease: false, assets: complete },
      { tag_name: "nightly", draft: false, prerelease: true, assets: complete },
    ]),
  })
  expect(await checkUpdate({ version: "1.7.0-beta.1" }, { ...mac, fetch: fetcher }))
    .toMatchObject({ available: true, version: "1.7.0-beta.2" })
  expect(await checkUpdate({ version: "1.7.0-beta.2" }, { ...mac, fetch: fetcher }))
    .toMatchObject({ available: false, version: "1.7.0-beta.2" })
})

test("update checks reject invalid input and metadata", async () => {
  const { fetcher } = fakeFetch({ [latest]: () => Response.json({ version: "1.6.1", tag: "1.6.1" }) })
  await expect(checkUpdate({ version: "latest" }, { ...mac, fetch: fetcher })).rejects.toThrow("Expected a MAJOR.MINOR.PATCH")
  await expect(checkUpdate({ version: "1.6.0" }, { ...mac, fetch: fetcher })).rejects.toThrow("Invalid release metadata")
  const offline = fakeFetch({})
  await expect(checkUpdate({ version: "1.6.0" }, { ...mac, fetch: offline.fetcher })).rejects.toThrow("Update server returned 404")
})

test("downloads must match the release checksum", async () => {
  const root = await mkdtemp(path.join(tmpdir(), "sesh-update-test-"))
  const asset = "awsesh-desktop-darwin-arm64.zip"
  const body = "packaged application"
  const digest = createHash("sha256").update(body).digest("hex")
  const base = "https://github.com/elva-labs/awsesh/releases/download/v1.6.1"
  try {
    const valid = fakeFetch({
      [`${base}/SHA256SUMS`]: () => new Response(`${"0".repeat(64)}  awsesh-linux-x64.tar.gz\n${digest}  ${asset}\n`),
      [`${base}/${asset}`]: () => new Response(body),
    })
    const file = await downloadRelease("1.6.1", asset, root, valid.fetcher)
    expect(await Bun.file(file).text()).toBe(body)

    const tampered = fakeFetch({
      [`${base}/SHA256SUMS`]: () => new Response(`${digest}  ${asset}\n`),
      [`${base}/${asset}`]: () => new Response("something else"),
    })
    await expect(downloadRelease("1.6.1", asset, root, tampered.fetcher)).rejects.toThrow("does not match its published checksum")

    const unlisted = fakeFetch({ [`${base}/SHA256SUMS`]: () => new Response(`${digest}  other.zip\n`) })
    await expect(downloadRelease("1.6.1", asset, root, unlisted.fetcher)).rejects.toThrow("has no checksum")
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})

test("installs validate their arguments before touching the network", async () => {
  await expect(installUpdate({ version: "../../evil", pid: 1 })).rejects.toThrow("Expected a MAJOR.MINOR.PATCH")
  await expect(installUpdate({ version: "1.6.1", pid: "1" })).rejects.toThrow("Expected the Sesh process ID")
  // Tests run from source under Bun, never from a packaged helper.
  await expect(installUpdate({ version: "1.6.1", pid: process.pid })).rejects.toThrow(/packaged Sesh build|not available on this platform/)
})

test("update requests run concurrently and answer by ID", async () => {
  const child = Bun.spawn([process.execPath, "run", path.join(import.meta.dir, "index.ts")], {
    stdin: "pipe", stdout: "pipe", stderr: "pipe", timeout: 10000,
  })
  child.stdin.write(`${JSON.stringify({ id: 7, operation: "checkUpdate", args: { version: "invalid" } })}\n`)
  child.stdin.end()
  const [stdout, code] = await Promise.all([new Response(child.stdout).text(), child.exited])
  expect(code).toBe(0)
  const response = JSON.parse(stdout.trim())
  expect(response.id).toBe(7)
  expect(response.error).toContain("Expected a MAJOR.MINOR.PATCH")
})

test("a starting helper confirms a pending update", async () => {
  await writeFile(launchMarker(), "")
  await confirmLaunch()
  expect(await Bun.file(launchMarker()).exists()).toBe(false)
  await confirmLaunch()
})

test.skipIf(process.platform === "win32")("the macOS swap keeps the new bundle once it starts and restores the old one otherwise", async () => {
  const root = await mkdtemp(path.join(tmpdir(), "sesh-swap-test-"))
  try {
    const bin = path.join(root, "bin")
    await mkdir(bin)
    // Stands in for LaunchServices: records each launch and, when told to, starts a helper that clears the marker.
    await writeFile(path.join(bin, "open"), `#!/bin/sh
echo "$(cat "$1/version")" >> "$CALLS"
[ "$STARTS" = yes ] && rm -f "$MARKER"
[ "$(cat "$1/version")" = new ] && [ "$STARTS" = no ] && exit 1
exit 0
`)
    await writeFile(path.join(bin, "pkill"), "#!/bin/sh\n")
    await chmod(path.join(bin, "open"), 0o755)
    await chmod(path.join(bin, "pkill"), 0o755)
    const swap = async (starts: string) => {
      const work = await mkdtemp(path.join(root, `${starts}-`))
      const target = path.join(work, "Applications", "Sesh.app")
      const update = path.join(work, "update")
      const staged = path.join(update, "Sesh.app")
      await mkdir(target, { recursive: true })
      await mkdir(staged, { recursive: true })
      await writeFile(path.join(target, "version"), "old")
      await writeFile(path.join(staged, "version"), "new")
      const script = path.join(work, "swap.sh")
      await writeFile(script, macosSwap)
      const calls = path.join(work, "calls")
      const marker = path.join(work, "marker")
      const child = Bun.spawn(["/bin/sh", script, "999999", target, staged, update, marker], {
        env: { ...process.env, PATH: `${bin}:${process.env.PATH}`, TMPDIR: work, CALLS: calls, MARKER: marker, STARTS: starts },
      })
      return {
        code: await child.exited,
        installed: await readFile(path.join(target, "version"), "utf8"),
        launched: (await readFile(calls, "utf8")).trim().split("\n"),
        leftovers: await Array.fromAsync(new Bun.Glob("*").scan({ cwd: path.dirname(target), dot: true, onlyFiles: false })),
        cleaned: !(await Bun.file(path.join(update, "Sesh.app", "version")).exists()) && !(await Bun.file(marker).exists()),
      }
    }
    expect(await swap("yes")).toEqual({ code: 0, installed: "new", launched: ["new"], leftovers: ["Sesh.app"], cleaned: true })
    expect(await swap("no")).toEqual({ code: 1, installed: "old", launched: ["new", "old"], leftovers: ["Sesh.app"], cleaned: true })
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})
