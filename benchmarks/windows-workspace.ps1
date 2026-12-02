$ErrorActionPreference = 'Stop'
$queue = [regex]::Match((Get-Content -Raw packages/desktop/src/main.rs), '(?s)fn setup\(.*?(?=\nfn poll\()').Value
$operations = [regex]::Matches($queue, 'state\.request\("(\w+)"') | ForEach-Object { $_.Groups[1].Value }
if ($operations[-1] -ne 'snapshot') { throw 'Unexpected desktop startup queue' }
$operations | ForEach-Object { @{operation=$_} | ConvertTo-Json -Compress } | bun packages/desktop/bridge/index.ts | ForEach-Object {
  if (($PSItem | ConvertFrom-Json).error) { throw $PSItem }
}
exit $LASTEXITCODE
