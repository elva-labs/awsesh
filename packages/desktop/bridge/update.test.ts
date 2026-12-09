import { expect, test } from "bun:test"
import { mkdir, mkdtemp, readFile, readdir, rm, stat, writeFile } from "node:fs/promises"
import { tmpdir } from "node:os"
import path from "node:path"

const scripts = path.join(import.meta.dir, "../update")
const absentPid = "2147483647"
const version = "1.6.1"
const powershellOverride = process.env.AWSESH_TEST_POWERSHELL

for (const scenario of [
  { launch: "confirmed", outcome: "keeps the confirmed update" },
  { launch: "failed", outcome: "rolls back after a failed launch" },
  { launch: "unconfirmed", outcome: "rolls back if startup is not confirmed" },
]) {
  const starts = scenario.launch === "confirmed"

  test.skipIf(process.platform === "win32")(`the macOS swap ${scenario.outcome}`, async () => {
    const work = await mkdtemp(path.join(tmpdir(), "sesh swap "))
    try {
      const bin = path.join(work, "bin")
      const target = path.join(work, "Applications", "Sesh.app")
      const root = path.join(path.dirname(target), ".sesh-update-fixture")
      const staged = path.join(root, "staged", "Sesh.app")
      const calls = path.join(work, "calls")
      const marker = `${target}.sesh-update-pending`
      await mkdir(bin)
      await mkdir(target, { recursive: true })
      await mkdir(staged, { recursive: true })
      await writeFile(path.join(target, "version"), "old")
      await writeFile(path.join(staged, "version"), "new")
      await writeFile(path.join(bin, "open"), `#!/bin/sh
version=$(cat "$1/version") || exit 1
echo "$version" >> "$CALLS"
if [ "$version" = new ]; then
  [ "$(cat "$MARKER")" = "$UPDATE_VERSION" ] || exit 1
  case "$LAUNCH_RESULT" in
    confirmed) rm -f "$MARKER" ;;
    failed) exit 1 ;;
  esac
fi
`, { mode: 0o755 })
      await writeFile(path.join(bin, "pkill"), "#!/bin/sh\nexit 0\n", { mode: 0o755 })
      await writeFile(path.join(bin, "sleep"), "#!/bin/sh\nexit 0\n", { mode: 0o755 })

      const child = Bun.spawn(["/bin/sh", path.join(scripts, "macos-swap.sh"), absentPid, target, staged, root, marker, version], {
        env: {
          ...process.env,
          PATH: `${bin}:/usr/bin:/bin`,
          TMPDIR: work,
          CALLS: calls,
          MARKER: marker,
          LAUNCH_RESULT: scenario.launch,
          UPDATE_VERSION: version,
        },
        stdout: "ignore",
        stderr: "pipe",
        timeout: 5000,
      })
      const [code, stderr] = await Promise.all([child.exited, new Response(child.stderr).text()])
      expect({ code, stderr }).toEqual({ code: starts ? 0 : 1, stderr: "" })
      expect(await readFile(path.join(target, "version"), "utf8")).toBe(starts ? "new" : "old")
      expect((await readFile(calls, "utf8")).trim().split(/\r?\n/)).toEqual(starts ? ["new"] : ["new", "old"])
      const log = await readFile(path.join(work, "sesh-update.log"), "utf8")
      if (scenario.launch === "failed") expect(log).toContain("the update did not open")
      if (scenario.launch === "unconfirmed") expect(log).toContain("the update did not start")
      expect(await readdir(path.dirname(target))).toEqual(["Sesh.app"])
      await expect(stat(root)).rejects.toMatchObject({ code: "ENOENT" })
      await expect(stat(marker)).rejects.toMatchObject({ code: "ENOENT" })
    } finally {
      await rm(work, { recursive: true, force: true })
    }
  }, 10000)

  test.skipIf(process.platform !== "win32" && !powershellOverride)(`the Windows swap ${scenario.outcome}`, async () => {
    const work = await mkdtemp(path.join(tmpdir(), "sesh swap "))
    try {
      const target = path.join(work, "Sesh installation")
      const root = path.join(work, "update")
      const staged = path.join(root, "staged", "Sesh")
      const calls = path.join(work, "calls")
      const marker = path.join(target, ".sesh-update-pending")
      const ready = path.join(root, "ready")
      const ack = path.join(root, "ack")
      const harness = path.join(work, "launch-fixture.ps1")
      await mkdir(target)
      await mkdir(staged, { recursive: true })
      await writeFile(path.join(target, "sesh.exe"), "old")
      await writeFile(path.join(target, "awsesh-sdk-linux-x64"), "old WSL helper")
      await writeFile(path.join(target, "LICENSE"), "old license")
      await writeFile(path.join(target, "awsesh-sdk.exe"), "legacy helper")
      await writeFile(path.join(staged, "sesh.exe"), "new")
      await writeFile(path.join(staged, "awsesh-sdk-linux-x64"), "new WSL helper")
      await writeFile(path.join(staged, "LICENSE"), "new license")
      // Replace process operations in the script's parent PowerShell scope.
      await writeFile(harness, `
function explorer.exe([string]$Executable) {
  $Version = Get-Content -LiteralPath $Executable -Raw
  Add-Content -LiteralPath $env:CALLS -Value $Version
  if ($Version -eq 'new') {
    if ((Get-Content -LiteralPath $env:MARKER -Raw) -ne $env:UPDATE_VERSION) {
      throw 'The launch marker has the wrong version'
    }
    switch ($env:LAUNCH_RESULT) {
      'confirmed' { Remove-Item -LiteralPath $env:MARKER -Force }
      'failed' { throw 'Fixture launch failed' }
      'unconfirmed' { $global:ConfirmationPending = $true }
    }
  }
}
function Get-Process([int]$Id) {
  if ($Id -ne ${absentPid}) { throw 'Unexpected application PID' }
  $Process = [pscustomobject]@{ HasExited = $false }
  $Process | Add-Member -MemberType ScriptMethod -Name WaitForExit -Value {
    Test-Path -LiteralPath $env:ACK
  }
  $Process
}
function Get-CimInstance {}
function taskkill.exe { throw 'The fixture must not kill a process' }
$global:ConfirmationPending = $false
$global:Elapsed = 0
function Get-Date([string]$Format) {
  if ($Format) { Microsoft.PowerShell.Utility\\Get-Date -Format $Format }
  else { (Microsoft.PowerShell.Utility\\Get-Date).AddSeconds($global:Elapsed) }
}
function Start-Sleep([int]$Milliseconds) {
  if ($global:ConfirmationPending) { $global:Elapsed += 61 }
  else { Microsoft.PowerShell.Utility\\Start-Sleep -Milliseconds $Milliseconds }
}
& $env:SWAP_SCRIPT -AppPid ${absentPid} -Target $env:TARGET -Staged $env:STAGED -Root $env:UPDATE_ROOT -Marker $env:MARKER -Ready $env:READY -Ack $env:ACK -Version $env:UPDATE_VERSION
exit $LASTEXITCODE
`)

      const child = Bun.spawn([powershellOverride || "powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", harness], {
        env: {
          ...process.env,
          TEMP: work,
          TMP: work,
          TMPDIR: work,
          CALLS: calls,
          MARKER: marker,
          LAUNCH_RESULT: scenario.launch,
          SWAP_SCRIPT: path.join(scripts, "windows-swap.ps1"),
          TARGET: target,
          STAGED: staged,
          UPDATE_ROOT: root,
          UPDATE_VERSION: version,
          READY: ready,
          ACK: ack,
        },
        stdout: "ignore",
        stderr: "pipe",
        timeout: 10000,
      })
      const completion = Promise.all([child.exited, new Response(child.stderr).text()])
      let acknowledged = false
      while (child.exitCode === null) {
        if (await Bun.file(ready).exists()) {
          await writeFile(ack, "")
          acknowledged = true
          break
        }
        await Bun.sleep(20)
      }
      const [code, stderr] = await completion
      expect({ code, stderr }).toEqual({ code: starts ? 0 : 1, stderr: "" })
      expect(acknowledged).toBe(true)
      expect(await readFile(path.join(target, "sesh.exe"), "utf8")).toBe(starts ? "new" : "old")
      expect(await readFile(path.join(target, "awsesh-sdk-linux-x64"), "utf8")).toBe(starts ? "new WSL helper" : "old WSL helper")
      expect(await readFile(path.join(target, "LICENSE"), "utf8")).toBe(starts ? "new license" : "old license")
      expect(await readFile(path.join(target, "awsesh-sdk.exe"), "utf8")).toBe("legacy helper")
      expect((await readFile(calls, "utf8")).trim().split(/\r?\n/)).toEqual(starts ? ["new"] : ["new", "old"])
      const log = await readFile(path.join(work, "sesh-update.log"), "utf8")
      if (scenario.launch === "failed") expect(log).toContain("Fixture launch failed")
      if (scenario.launch === "unconfirmed") expect(log).toContain("the update did not start")
      expect((await readdir(target)).sort()).toEqual(["LICENSE", "awsesh-sdk-linux-x64", "awsesh-sdk.exe", "sesh.exe"])
      await expect(stat(root)).rejects.toMatchObject({ code: "ENOENT" })
      await expect(stat(marker)).rejects.toMatchObject({ code: "ENOENT" })
    } finally {
      await rm(work, { recursive: true, force: true })
    }
  }, 15000)
}
