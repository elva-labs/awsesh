param([Parameter(Mandatory)] [string] $Executable)
$ErrorActionPreference = 'Stop'
Add-Type -Name Placement -Namespace Windows -MemberDefinition @'
[DllImport("user32.dll", SetLastError=true)]
public static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int width, int height, uint flags);
'@
$env:XDG_CONFIG_HOME = Join-Path $env:TEMP ([guid]::NewGuid())
$config = New-Item -ItemType Directory -Path "$env:XDG_CONFIG_HOME/awsesh" -Force
$lock = [IO.File]::Open("$config/window.json.tmp", 'CreateNew', 'ReadWrite', 'None')
try {
  $app = Start-Process $Executable -PassThru
  $deadline = [DateTime]::UtcNow.AddSeconds(30)
  do {
    $app.Refresh()
    if ($app.HasExited -or [DateTime]::UtcNow -gt $deadline) { throw 'Window did not open' }
    if ($app.MainWindowHandle -ne 0) { break }
    Start-Sleep -Milliseconds 50
  } while ($true)
  if (-not [Windows.Placement]::SetWindowPos($app.MainWindowHandle, [IntPtr]::Zero, 41, 52, 1100, 700, 0x14)) { throw 'Could not position window' }
  Start-Sleep -Milliseconds 1100
  if (-not $app.CloseMainWindow() -or -not $app.WaitForExit(15000) -or $app.ExitCode -ne 0) { throw 'Window did not close normally' }
  $saved = if (Test-Path "$config/window.json") { Get-Content -Raw "$config/window.json" | ConvertFrom-Json }
  Write-Output "RESULT placement persisted=$([bool]$saved) x=$($saved.x) y=$($saved.y)"
} finally {
  if ($app -and -not $app.HasExited) { $app.Kill() }
  $lock.Dispose()
  Remove-Item $env:XDG_CONFIG_HOME -Recurse -Force
}
