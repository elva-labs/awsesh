param(
  [int]$AppPid, [string]$Target, [string]$Staged, [string]$Root, [string]$Marker,
  [string]$Ready, [string]$Ack, [string]$Version
)
$ErrorActionPreference = 'Stop'
$log = Join-Path ([IO.Path]::GetTempPath()) 'sesh-update.log'
function Say([string]$Text) { Add-Content -LiteralPath $log -Value "$(Get-Date -Format s) $Text" -ErrorAction SilentlyContinue }
# Explorer starts Sesh the way a user would. Defender's ransomware protection can block
# PowerShell from starting it directly.
function Launch { & explorer.exe (Join-Path $Target 'sesh.exe') }
function Stop-Installed {
  Get-CimInstance Win32_Process -ErrorAction SilentlyContinue |
    Where-Object { $_.ExecutablePath -and $_.ExecutablePath.Equals((Join-Path $Target 'sesh.exe'), 'OrdinalIgnoreCase') } |
    ForEach-Object { try { & taskkill.exe /PID $_.ProcessId /T /F | Out-Null } catch {} }
}
function Retry([scriptblock]$Action) {
  for ($attempt = 0; ; $attempt++) {
    try { & $Action; return } catch { if ($attempt -ge 50) { throw }; Start-Sleep -Milliseconds 200 }
  }
}
$backup = Join-Path $Target '.sesh-update-previous'
try {
  if ((Test-Path -LiteralPath $backup) -or (Test-Path -LiteralPath $Marker)) {
    throw 'A previous update is pending or has not been restored'
  }
  $process = Get-Process -Id $AppPid
  # Hold the original process handle before authorizing Sesh to exit.
  $null = $process.Handle
  $null = $process.Handle
  [IO.File]::WriteAllText($Ready, '')
  $deadline = (Get-Date).AddSeconds(10)
  while (-not (Test-Path -LiteralPath $Ack)) {
    if (($process.HasExited -or (Get-Date) -gt $deadline) -and -not (Test-Path -LiteralPath $Ack)) {
      throw 'Sesh did not acknowledge the update'
    }
    Start-Sleep -Milliseconds 100
  }
  if (-not $process.WaitForExit(120000)) { throw 'Sesh did not exit' }
} catch {
  Say "update cancelled: $_"
  Remove-Item -LiteralPath $Root -Recurse -Force -ErrorAction SilentlyContinue
  exit 1
}
$replaced = New-Object System.Collections.Generic.List[string]
$written = New-Object System.Collections.Generic.List[string]
$backupCreated = $false
$markerCreated = $false
try {
  New-Item -ItemType Directory -Path $backup | Out-Null
  $backupCreated = $true
  foreach ($file in Get-ChildItem -LiteralPath $Staged -File) {
    $destination = Join-Path $Target $file.Name
    if (Test-Path -LiteralPath $destination) {
      if (-not (Test-Path -LiteralPath $destination -PathType Leaf)) { throw "$destination is not a file" }
      Retry { Move-Item -LiteralPath $destination -Destination (Join-Path $backup $file.Name) }
      $replaced.Add($file.Name)
    }
    $written.Add($file.Name)
    Retry { Copy-Item -LiteralPath $file.FullName -Destination $destination -Force }
  }
  $stream = [IO.File]::Open($Marker, 'CreateNew')
  $markerCreated = $true
  try {
    $bytes = [Text.Encoding]::UTF8.GetBytes([string]$Version)
    $stream.Write($bytes, 0, $bytes.Length)
  } finally { $stream.Dispose() }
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
  if ($markerCreated) { Stop-Installed }
  if ($backupCreated) {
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
      exit 1
    }
    Launch
  }
  exit 1
} finally {
  if ($markerCreated) { Remove-Item -LiteralPath $Marker -Force -ErrorAction SilentlyContinue }
  Remove-Item -LiteralPath $Root -Recurse -Force -ErrorAction SilentlyContinue
}
