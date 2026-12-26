# Exercise real NTFS mounts inside two new disposable virtual disks.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Use a disposable hosted Windows worker'
}
if (Get-PSDrive Z -ErrorAction SilentlyContinue) { throw 'Z must be free' }
$work = New-Item -ItemType Directory -Path (Join-Path $env:RUNNER_TEMP 'aura-volumes')
$cli = (Resolve-Path target/release/anamaaura.exe).Path
function Invoke-DiskScript([string[]] $Lines) {
    $file = Join-Path $work.FullName 'disk.txt'
    $Lines | Set-Content -Encoding ascii $file
    diskpart.exe /s $file
    if ($LASTEXITCODE) { throw 'Diskpart failed' }
}
function New-TestVolume([string] $Image) {
    if (Test-Path -LiteralPath $Image) { throw 'Expected a new disk' }
    Invoke-DiskScript @(
        ('create vdisk file="{0}" maximum=128 type=expandable' -f $Image),
        ('select vdisk file="{0}"' -f $Image),
        'attach vdisk', 'create partition primary', 'format fs=ntfs quick label=AuraTest', 'assign letter=Z'
    )
    if ((Get-Volume -DriveLetter Z).FileSystemLabel -ne 'AuraTest') { throw 'Wrong volume' }
}
function Get-IndexState {
    $state = & $cli --json --index-status | ConvertFrom-Json
    if ($LASTEXITCODE -or $null -eq $state.ready) { throw 'Missing index status' }
    return $state
}
function Test-Rebuild {
    $report = & $cli --json --rebuild-index | ConvertFrom-Json
    if ($LASTEXITCODE -or $report.backend -ne 'scan' -or $report.entries -lt 1) { throw 'Rebuild failed' }
    $state = Get-IndexState
    if (!$state.ready -or $state.volumes.Count -ne 1 -or $state.volumes[0] -ne 'Z:') { throw 'Wrong scope' }
    $hits = & $cli --json 'type:file auraunique'
    if ($LASTEXITCODE -or ($hits -join '') -notmatch 'auraunique.txt') { throw 'Missing fixture' }
}
$original = $env:LOCALAPPDATA
try {
    $env:LOCALAPPDATA = $work.FullName
    $profileDir = New-Item -ItemType Directory (Join-Path $work.FullName 'LocalContextEngine')
    $settings = Join-Path $profileDir.FullName 'settings.json'
    '{"indexedDrives":["Z"],"indexBackend":"scan"}' | Set-Content -Encoding ascii $settings
    $first = Join-Path $work.FullName 'first.vhd'
    New-TestVolume $first
    'synthetic' | Set-Content Z:\auraunique.txt
    Test-Rebuild
    $cache = (Get-IndexState).cachePath
    if ((Split-Path $cache) -ne $profileDir.FullName) { throw 'Unexpected cache path' }
    [IO.File]::WriteAllBytes($cache, [byte[]](0x81, 0xa7))
    if ((Get-IndexState).ready) { throw 'Accepted a truncated cache' }
    Test-Rebuild
    Dismount-DiskImage -ImagePath $first
    if ((Test-Path Z:\) -or (Get-IndexState).ready) { throw 'Accepted offline state' }
    Invoke-DiskScript @(('select vdisk file="{0}"' -f $first), 'attach vdisk')
    if (!(Test-Path Z:\auraunique.txt)) { throw 'Mount point did not return' }
    if (!(Get-IndexState).ready) { throw 'Same-volume recovery failed' }
    Dismount-DiskImage -ImagePath $first
    New-TestVolume (Join-Path $work.FullName 'second.vhd')
    $replacement = Get-IndexState
    if ($replacement.ready -or $replacement.entries) { throw 'Reused a different volume cache' }
    Write-Output 'Verified cache corruption, NTFS detach/reattach and drive-letter reuse'
} finally {
    $env:LOCALAPPDATA = $original
    foreach ($image in Get-ChildItem $work.FullName -Filter '*.vhd') {
        if ((Get-DiskImage -ImagePath $image.FullName).Attached) {
            Dismount-DiskImage -ImagePath $image.FullName
        }
    }
}
