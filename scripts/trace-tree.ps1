# The ETL includes other processes and must stay on the disposable machine.
param(
    [Parameter(Mandatory)][ValidateSet('Desktop','Service')][string]$Role,
    [Parameter(Mandatory)][scriptblock]$Exercise
)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Requires an isolated Windows worker'
}
$trace = Join-Path $env:RUNNER_TEMP "Aura-$Role-$PID.etl"
$session = "AuraTree$Role"
$network = 'Microsoft-Windows-Kernel-Network'
$process = 'Microsoft-Windows-Kernel-Process'
$providers = Join-Path $env:RUNNER_TEMP "Aura-$Role.providers"
@(
    "{0:B} 0xffffffffffffffff 5" -f (Get-WinEvent -ListProvider $network).Id
    "{0:B} 0x10 5" -f (Get-WinEvent -ListProvider $process).Id
) | Set-Content -Encoding ascii $providers
logman start $session -ets -pf $providers -o $trace
if ($LASTEXITCODE) { throw 'Could not start trace' }
try {
    $udp = [Net.Sockets.UdpClient]::new(0)
    try {
        $null = $udp.Send([byte[]](1,2,3), 3, '127.0.0.1', $udp.Client.LocalEndPoint.Port)
    } finally { $udp.Dispose() }
    & $Exercise
    Start-Sleep -Seconds 4
    logman query $session -ets
    if ($LASTEXITCODE) { throw 'Trace interrupted' }
} finally {
    logman stop $session -ets
    if ($LASTEXITCODE) { throw 'Trace stop failed' }
}
$images = if ($Role -eq 'Desktop') { @('anamaaura-desktop.exe') } else { @('lce-index-service.exe','anamaaura.exe') }
$active = @{}
$starts = 0
$children = 0
$webviews = 0
$controls = 0
$direct = 0
$nested = 0
$events = 0
$types = @{}
$nonLoopback = 0
$loopback = 0
$unknown = 0
Get-WinEvent -Path $trace -Oldest | ForEach-Object {
    if ($_.ProviderName -eq $network -or ($_.ProviderName -eq $process -and $_.Id -in 1,2)) {
        $fields = @{}
        foreach ($item in ([xml]$_.ToXml()).Event.EventData.Data) {
            $fields[$item.Name] = $item.'#text'
        }
        if ($_.ProviderName -eq $process) {
            $key = [long]$fields.ProcessID
            if ($_.Id -eq 2) {
                $active.Remove($key)
            } else {
                $image = [IO.Path]::GetFileName($fields.ImageName)
                if ($image -in $images) {
                    $active[$key] = 'root'
                    $starts++
                } elseif ($active.ContainsKey([long]$fields.ParentProcessID)) {
                    $active[$key] = 'child'
                    $children++
                    if ($image -eq 'msedgewebview2.exe') { $webviews++ }
                }
            }
        } else {
            $events++
            $owner = [long]$_.ProcessId
            if ($fields.ContainsKey('PID')) { $owner = [long]$fields.PID }
            if ($owner -eq $PID -and $_.Id -eq 42) { $controls++ }
            if ($active.ContainsKey($owner)) {
                $types[$_.Id]++
                # Keep endpoints private. Classify IPv4 TCP send/connect and UDP send.
                if ($_.Id -in 10,12,42) {
                    $address = $null
                    $raw = [string]$fields.daddr
                    if ($raw -match '^\d+$') {
                        $address = [Net.IPAddress]::new([long]$raw)
                    } elseif ($raw -and [Net.IPAddress]::TryParse($raw, [ref]$address)) {
                        # Provider already formatted the address.
                    }
                    if (!$address) { $unknown++ }
                    elseif ([Net.IPAddress]::IsLoopback($address)) { $loopback++ }
                    else { $nonLoopback++ }
                }
            }
            if ($active[$owner] -eq 'root') { $direct++ }
            if ($active[$owner] -eq 'child') { $nested++ }
        }
    }
}
$summary = ($types.GetEnumerator() | Sort-Object Key | ForEach-Object { "$($_.Key)=$($_.Value)" }) -join ','
Write-Output "ETW target event IDs $summary IPv4 send/connect loopback=$loopback other=$nonLoopback unknown=$unknown"
Write-Output "ETW $Role roots=$starts descendants=$children WebView2=$webviews events=$events control=$controls rootTraffic=$direct childTraffic=$nested live=$($active.Count)"
if (!$starts -or !$controls -or $direct -or $nested -or $active.Count) { throw 'Runtime network traffic or incomplete trace' }
if ($Role -eq 'Desktop' -and !$webviews) { throw 'Missing WebView2 process evidence' }
if ($Role -eq 'Service' -and $starts -lt 8) { throw 'Incomplete lifecycle' }
