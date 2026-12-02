param([switch] $Check)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
function Compare-Commands([string] $BaseCommand, [string] $HeadCommand) {
  if ($Check) {
    bunx @hona/strobe@0.44.1 run --check --base $BaseCommand --head $HeadCommand
  } else {
    bunx @hona/strobe@0.44.1 run --primary run.duration --base $BaseCommand --head $HeadCommand
  }
}
$repo = git rev-parse --show-toplevel
$workspace = New-Item -ItemType Directory -Path (Join-Path $env:TEMP "awsesh-paired-$([guid]::NewGuid())")
Push-Location $workspace
try {
  foreach ($variant in @(
    @{name='base'; ref='818037ff36d96dc541259ccb37facdc839c6c50b'},
    @{name='version'; ref='9d2e6dd'},
    @{name='desktop'; ref='f3962b0'}
  )) {
    $name = $variant.name
    git -C $repo archive -o "$workspace/$name.zip" $variant.ref
    Expand-Archive "$name.zip" $name
    Push-Location $name
    try {
      bun install --frozen-lockfile
      if ($name -ne 'desktop') {
        bun run packages/awsesh/script/build.ts --single --skip-install
      }
      if ($name -ne 'version') {
        $queue = [regex]::Match((Get-Content -Raw packages/desktop/src/main.rs), '(?s)fn setup\(.*?(?=\nfn poll\()').Value
        $operations = [regex]::Matches($queue, 'state\.request\("(\w+)"') | ForEach-Object { $_.Groups[1].Value }
        if ($operations[-1] -ne 'snapshot') { throw 'Unexpected desktop startup queue' }
        $operations | ForEach-Object { @{operation=$_} | ConvertTo-Json -Compress } | Set-Content -Encoding utf8NoBOM requests.jsonl
      }
    } finally { Pop-Location }
  }
  $cli = 'packages\awsesh\dist\awsesh-windows-x64\bin\awsesh.exe --version'
  Compare-Commands ".\base\$cli" ".\version\$cli"
  New-Item -ItemType Directory -Path "$workspace\home" | Out-Null
  Copy-Item "$PSScriptRoot/windows-snapshot.ts" .
  Compare-Commands 'bun windows-snapshot.ts base' 'bun windows-snapshot.ts desktop'
} finally {
  Pop-Location
}
