import { spawn } from "node:child_process"
import { createHash } from "node:crypto"
import { constants } from "node:fs"
import { access, mkdir, mkdtemp, rm, stat, writeFile } from "node:fs/promises"
import { tmpdir } from "node:os"
import path from "node:path"

const repository = "elva-labs/awsesh"
const VERSION = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-beta\.(0|[1-9]\d*))?$/

export interface UpdateCheck {
  supported: boolean
  available: boolean
  version: string | null
  url: string | null
  /** Set when a package manager owns the install, so Sesh must not replace its files. */
  command: string | null
}

interface Options {
  fetch?: typeof fetch
  platform?: NodeJS.Platform
  arch?: string
  executable?: string
}

const scoopCommand = "scoop update awsesh-desktop"

/** Scoop writes these next to every app version it installs; older Scoop releases omit the prefix. */
async function scoopManaged(executable: string) {
  const directory = path.dirname(executable)
  const exists = (name: string) => stat(path.join(directory, name)).then((item) => item.isFile(), () => false)
  for (const prefix of ["scoop-", ""]) {
    if (await exists(`${prefix}manifest.json`) && await exists(`${prefix}install.json`)) return true
  }
  return false
}

/** Created by the swap script and removed by the next helper that starts, proving the new build runs. */
export const launchMarker = () => path.join(tmpdir(), "sesh-update-pending")

export async function confirmLaunch() {
  await rm(launchMarker(), { force: true }).catch(() => undefined)
}

function parse(version: string) {
  const match = VERSION.exec(version)
  if (!match) return undefined
  // A stable release sorts after every beta of the same version.
  return [Number(match[1]), Number(match[2]), Number(match[3]), match[4] === undefined ? Infinity : Number(match[4])]
}

function requireVersion(value: unknown) {
  if (typeof value !== "string" || !parse(value)) throw new Error("Expected a MAJOR.MINOR.PATCH or MAJOR.MINOR.PATCH-beta.N version")
  return value
}

export function compareVersions(first: string, second: string) {
  const a = parse(first)
  const b = parse(second)
  if (!a || !b) throw new Error("Invalid version")
  for (let index = 0; index < a.length; index++) {
    if (a[index] !== b[index]) return a[index] < b[index] ? -1 : 1
  }
  return 0
}

export function desktopAsset(platform: NodeJS.Platform = process.platform, arch: string = process.arch) {
  if (platform === "darwin" && arch === "arm64") return "awsesh-desktop-darwin-arm64.zip"
  if (platform === "win32" && arch === "x64") return "awsesh-desktop-win32-x64.zip"
  return undefined
}

function releaseUrl(version: string) {
  return `https://github.com/${repository}/releases/tag/v${version}`
}

async function get(fetcher: typeof fetch, url: string, timeout: number) {
  const response = await fetcher(url, {
    headers: { "User-Agent": "Sesh", Accept: url.startsWith("https://api.github.com/") ? "application/vnd.github+json" : "*/*" },
    redirect: "follow",
    signal: AbortSignal.timeout(timeout),
  })
  if (!response.ok) throw new Error(`Update server returned ${response.status}`)
  return response
}

/** Finds the newest release for the running build's channel. Beta builds also see stable releases. */
export async function checkUpdate(args: Record<string, unknown>, options: Options = {}): Promise<UpdateCheck> {
  const current = requireVersion(args.version)
  const fetcher = options.fetch ?? fetch
  const platform = options.platform ?? process.platform
  const asset = desktopAsset(platform, options.arch)
  if (!asset) return { supported: false, available: false, version: null, url: null, command: null }
  const command = platform === "win32" && await scoopManaged(options.executable ?? process.execPath) ? scoopCommand : null
  let latest: string | undefined
  if (current.includes("-beta.")) {
    const response = await get(fetcher, `https://api.github.com/repos/${repository}/releases?per_page=30`, 15_000)
    const releases: unknown = await response.json()
    if (!Array.isArray(releases)) throw new Error("Invalid release list")
    for (const release of releases) {
      if (!release || typeof release !== "object" || release.draft === true || typeof release.tag_name !== "string") continue
      const version = release.tag_name.replace(/^v/, "")
      const names = Array.isArray(release.assets) ? release.assets.map((item: { name?: unknown }) => item?.name) : []
      if (!parse(version) || !release.tag_name.startsWith("v") || !names.includes(asset) || !names.includes("SHA256SUMS")) continue
      if (!latest || compareVersions(version, latest) > 0) latest = version
    }
  } else {
    // The release download redirect is served by GitHub's CDN and is not subject to the API rate limit.
    const response = await get(fetcher, `https://github.com/${repository}/releases/latest/download/release.json`, 15_000)
    const release: unknown = await response.json()
    if (!release || typeof release !== "object" || !("version" in release) || typeof release.version !== "string"
      || !parse(release.version) || !("tag" in release) || release.tag !== `v${release.version}`) {
      throw new Error("Invalid release metadata")
    }
    latest = release.version
  }
  if (!latest) return { supported: true, available: false, version: null, url: null, command }
  return { supported: true, available: compareVersions(latest, current) > 0, version: latest, url: releaseUrl(latest), command }
}

/** Downloads a release asset and verifies it against the release's SHA256SUMS. */
export async function downloadRelease(version: string, asset: string, directory: string, fetcher: typeof fetch = fetch) {
  const base = `https://github.com/${repository}/releases/download/v${version}`
  const sums = await (await get(fetcher, `${base}/SHA256SUMS`, 30_000)).text()
  const expected = sums.split("\n").map((line) => /^([a-f0-9]{64}) {2}(.+)$/.exec(line.trim())).find((match) => match?.[2] === asset)?.[1]
  if (!expected) throw new Error(`The ${version} release has no checksum for ${asset}`)
  const response = await get(fetcher, `${base}/${asset}`, 600_000)
  if (!response.body) throw new Error("Empty update download")
  const file = path.join(directory, asset)
  const hash = createHash("sha256")
  const writer = Bun.file(file).writer()
  for await (const chunk of response.body) {
    hash.update(chunk)
    writer.write(chunk)
  }
  await writer.end()
  if (hash.digest("hex") !== expected) throw new Error("The downloaded update does not match its published checksum")
  return file
}

async function run(command: string[]) {
  const child = Bun.spawn(command, { stdout: "pipe", stderr: "pipe" })
  const [stdout, stderr, code] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited])
  if (code !== 0) throw new Error(`${path.basename(command[0])} failed: ${stderr.trim() || `exit ${code}`}`)
  return { stdout: stdout.trim(), stderr: stderr.trim() }
}

async function teamIdentifier(app: string) {
  const { stderr } = await run(["/usr/bin/codesign", "-dv", "--verbose=2", app])
  const team = /^TeamIdentifier=(.+)$/m.exec(stderr)?.[1]
  return team && team !== "not set" ? team : undefined
}

async function writable(directory: string) {
  try {
    await access(directory, constants.W_OK)
    if (process.platform === "win32") {
      // access() ignores Windows ACLs, so prove it with a real file.
      const probe = path.join(directory, `.sesh-update-${process.pid}`)
      await writeFile(probe, "")
      await rm(probe, { force: true })
    }
    return true
  } catch {
    return false
  }
}

// Waits for Sesh to exit and swaps the bundle. The previous bundle is kept until the new one
// starts and its helper removes the marker; otherwise the previous bundle is restored and opened.
export const macosSwap = `#!/bin/sh
pid="$1"; target="$2"; staged="$3"; root="$4"; marker="$5"
log="\${TMPDIR:-/tmp}/sesh-update.log"
say() { echo "$(date '+%Y-%m-%dT%H:%M:%S') $*" >> "$log"; }
i=0
while kill -0 "$pid" 2>/dev/null; do
  i=$((i + 1))
  if [ "$i" -gt 600 ]; then say "Sesh did not exit"; rm -rf "$root"; exit 1; fi
  sleep 0.2
done
backup="$(dirname "$target")/.sesh-update-previous.app"
rm -rf "$backup"
if ! mv "$target" "$backup"; then
  say "could not move the current bundle aside"; open "$target"; rm -rf "$root"; exit 1
fi
restore() {
  pkill -f "$target/Contents/MacOS/" 2>/dev/null
  sleep 1
  rm -rf "$target" && mv "$backup" "$target" && say "restored the previous version"
  open "$target"
  rm -f "$marker"
  rm -rf "$root"
  exit 1
}
mv "$staged" "$target" || { say "could not move the update into place"; restore; }
: > "$marker"
open "$target" || { say "the update did not open"; restore; }
i=0
while [ -e "$marker" ]; do
  i=$((i + 1))
  if [ "$i" -gt 300 ]; then say "the update did not start"; restore; fi
  sleep 0.2
done
say "updated $target"
rm -rf "$backup" "$root"
`

// Replaces files in place, keeping every replaced file until the new version starts and its
// helper removes the marker. Any failure puts the whole previous installation back.
export const windowsSwap = `param([int]$AppPid, [int]$HelperPid, [string]$Target, [string]$Staged, [string]$Root, [string]$Marker)
$ErrorActionPreference = 'Stop'
$log = Join-Path ([IO.Path]::GetTempPath()) 'sesh-update.log'
function Say([string]$Text) { Add-Content -LiteralPath $log -Value "$(Get-Date -Format s) $Text" -ErrorAction SilentlyContinue }
# Explorer starts Sesh the way a user would. Defender's ransomware protection can block
# PowerShell from starting it directly.
function Launch { & explorer.exe (Join-Path $Target 'sesh.exe') }
function Stop-Installed {
  Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith("$Target\\", 'OrdinalIgnoreCase') } |
    ForEach-Object { try { & taskkill.exe /PID $_.ProcessId /T /F | Out-Null } catch {} }
}
function Retry([scriptblock]$Action) {
  for ($attempt = 0; ; $attempt++) {
    try { & $Action; return } catch { if ($attempt -ge 50) { throw }; Start-Sleep -Milliseconds 200 }
  }
}
try {
  $deadline = (Get-Date).AddMinutes(2)
  foreach ($id in @($AppPid, $HelperPid)) {
    $process = Get-Process -Id $id -ErrorAction SilentlyContinue
    if ($process) {
      $remaining = [int][Math]::Max(0, ($deadline - (Get-Date)).TotalMilliseconds)
      if (-not $process.WaitForExit($remaining)) { throw 'Sesh did not exit' }
    }
  }
} catch {
  Say "update cancelled: $_"
  Remove-Item -LiteralPath $Root -Recurse -Force -ErrorAction SilentlyContinue
  exit 1
}
$backup = Join-Path $Target '.sesh-update-previous'
$replaced = New-Object System.Collections.Generic.List[string]
$written = New-Object System.Collections.Generic.List[string]
try {
  if (Test-Path -LiteralPath $backup) { Remove-Item -LiteralPath $backup -Recurse -Force }
  New-Item -ItemType Directory -Path $backup | Out-Null
  foreach ($file in Get-ChildItem -LiteralPath $Staged -File) {
    $destination = Join-Path $Target $file.Name
    if (Test-Path -LiteralPath $destination) {
      Retry { Move-Item -LiteralPath $destination -Destination (Join-Path $backup $file.Name) }
      $replaced.Add($file.Name)
    }
    $written.Add($file.Name)
    Retry { Copy-Item -LiteralPath $file.FullName -Destination $destination -Force }
  }
  New-Item -ItemType File -Path $Marker -Force | Out-Null
  Launch
  $started = (Get-Date).AddMinutes(1)
  while (Test-Path -LiteralPath $Marker) {
    if ((Get-Date) -gt $started) { throw 'the update did not start' }
    Start-Sleep -Milliseconds 200
  }
  Say "updated $Target"
  Remove-Item -LiteralPath $backup -Recurse -Force -ErrorAction SilentlyContinue
} catch {
  Say "update failed: $_"
  Stop-Installed
  try {
    foreach ($name in $written) {
      $path = Join-Path $Target $name
      Retry { if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path -Force } }
    }
    foreach ($name in $replaced) {
      Retry { Move-Item -LiteralPath (Join-Path $backup $name) -Destination (Join-Path $Target $name) }
    }
    Remove-Item -LiteralPath $backup -Recurse -Force -ErrorAction SilentlyContinue
    Say 'restored the previous version'
  } catch {
    Say "could not restore the previous version from $backup ($_)"
  }
  Launch
} finally {
  Remove-Item -LiteralPath $Marker -Force -ErrorAction SilentlyContinue
  Remove-Item -LiteralPath $Root -Recurse -Force -ErrorAction SilentlyContinue
}
`

function detach(command: string, args: string[]) {
  spawn(command, args, { detached: true, stdio: "ignore" }).unref()
}

/**
 * Starts the Windows swap script so it outlives the helper. Bun's children are killed with the
 * helper, and a detached PowerShell has no console and exits at once, so a short-lived PowerShell
 * starts the script through .NET, which leaves the helper's job and keeps a hidden console.
 */
async function startWindowsSwap(powershell: string, args: string[]) {
  const quote = (value: string) => `'${value.replaceAll("'", "''")}'`
  const commandLine = args.map((value) => `"${value}"`).join(" ")
  const launcher = `$start = New-Object System.Diagnostics.ProcessStartInfo ${quote(powershell)}, ${quote(commandLine)}
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
[void][System.Diagnostics.Process]::Start($start)`
  // The script inherits the launcher's handles, so they must not be pipes this helper waits on.
  const child = spawn(powershell, ["-NoProfile", "-NonInteractive", "-EncodedCommand", Buffer.from(launcher, "utf16le").toString("base64")], {
    stdio: "ignore",
    windowsHide: true,
  })
  const code = await new Promise((resolve, reject) => child.once("error", reject).once("exit", resolve))
  if (code !== 0) throw new Error(`Could not start the update (PowerShell exited with ${code})`)
}

/**
 * Downloads and verifies the release, then starts a detached process that swaps it in after
 * Sesh exits. The caller must quit Sesh once this resolves.
 */
export async function installUpdate(args: Record<string, unknown>) {
  const version = requireVersion(args.version)
  const pid = args.pid
  if (typeof pid !== "number" || !Number.isSafeInteger(pid) || pid <= 0) throw new Error("Expected the Sesh process ID")
  const asset = desktopAsset()
  if (!asset) throw new Error("Updates are not available on this platform")
  const executable = path.basename(process.execPath).toLowerCase()
  const directory = path.dirname(process.execPath)
  const target = process.platform === "darwin" ? path.resolve(directory, "../..") : directory
  const packaged = process.platform === "darwin"
    ? executable === "awsesh-sdk" && target.endsWith(".app")
    : executable === "awsesh-sdk.exe"
  if (!packaged) throw new Error("Updates can only be installed from a packaged Sesh build")
  if (process.platform === "win32" && await scoopManaged(process.execPath)) {
    throw new Error(`Scoop manages this installation. Update with: ${scoopCommand}`)
  }
  // Replacing a macOS bundle renames it, which needs write access to both it and its parent.
  const directories = process.platform === "darwin" ? [path.dirname(target), target] : [target]
  if (!(await Promise.all(directories.map(writable))).every(Boolean)) {
    throw new Error(process.platform === "darwin"
      ? "Sesh cannot replace itself here. Update with: brew upgrade --cask awsesh-desktop"
      : "Sesh cannot replace itself here. Update with: scoop update awsesh-desktop")
  }
  const root = await mkdtemp(path.join(tmpdir(), "sesh-update-"))
  try {
    const archive = await downloadRelease(version, asset, root)
    const extracted = path.join(root, "staged")
    await mkdir(extracted)
    if (process.platform === "darwin") {
      await run(["/usr/bin/ditto", "-x", "-k", archive, extracted])
      const staged = path.join(extracted, "Sesh.app")
      const plist = path.join(staged, "Contents/Info.plist")
      const field = async (key: string) => (await run(["/usr/bin/plutil", "-extract", key, "raw", "-o", "-", plist])).stdout
      if (await field("CFBundleIdentifier") !== "se.elva.awsesh.desktop" || await field("AWSESHReleaseVersion") !== version) {
        throw new Error("The downloaded update is not the expected Sesh release")
      }
      await run(["/usr/bin/codesign", "--verify", "--deep", "--strict", staged])
      await run(["/usr/sbin/spctl", "--assess", "--type", "execute", staged])
      const team = await teamIdentifier(target)
      if (team && await teamIdentifier(staged) !== team) throw new Error("The downloaded update is signed by a different developer")
      await rm(archive)
      const script = path.join(root, "swap.sh")
      await writeFile(script, macosSwap, { mode: 0o700 })
      detach("/bin/sh", [script, String(pid), target, staged, root, launchMarker()])
    } else {
      const system = process.env.SystemRoot ?? "C:\\Windows"
      await run([path.join(system, "System32", "tar.exe"), "-xf", archive, "-C", extracted])
      const staged = path.join(extracted, "Sesh")
      for (const name of ["sesh.exe", "awsesh-sdk.exe"]) {
        if (!(await stat(path.join(staged, name)).catch(() => undefined))?.isFile()) throw new Error(`The downloaded update is missing ${name}`)
      }
      await rm(archive)
      const script = path.join(root, "swap.ps1")
      await writeFile(script, windowsSwap)
      await startWindowsSwap(path.join(system, "System32", "WindowsPowerShell", "v1.0", "powershell.exe"), [
        "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", script,
        "-AppPid", String(pid), "-HelperPid", String(process.pid), "-Target", target, "-Staged", staged, "-Root", root, "-Marker", launchMarker(),
      ])
    }
  } catch (error) {
    await rm(root, { recursive: true, force: true })
    throw error
  }
  return { version }
}
