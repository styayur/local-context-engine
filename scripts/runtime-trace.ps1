# Keep system-wide events on the disposable machine. Only emit counters.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Requires a disposable Windows worker'
}
$work = New-Item -ItemType Directory -Path (Join-Path $env:RUNNER_TEMP 'aura-trace')
$trace = Join-Path $work.FullName 'runtime.etl'
$session = 'AuraNetwork'
$provider = 'Microsoft-Windows-Kernel-Network'
$requests = Join-Path $work.FullName 'requests.jsonl'
@(
    '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_capabilities","arguments":{}}}'
    '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"index_status","arguments":{}}}'
    '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"search","arguments":{"kind":"port","limit":2}}}'
    '{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"search_content","arguments":{"query":"example"}}}'
) | Set-Content -Encoding ascii $requests
$targets = @()
$profilePath = $env:LOCALAPPDATA
logman start $session -ets -p $provider 0xffffffffffffffff 5 -o $trace
if ($LASTEXITCODE) { throw 'Could not start kernel trace' }
try {
    $udp = [Net.Sockets.UdpClient]::new(0)
    try {
        $null = $udp.Send([byte[]](1,2,3), 3, '127.0.0.1', $udp.Client.LocalEndPoint.Port)
    } finally { $udp.Dispose() }
    $env:LOCALAPPDATA = $work.FullName
    foreach ($name in 'anamaaura','localsearch','anamaaura-mcp','localsearch-mcp') {
        $output = Join-Path $work.FullName "$name.json"
        $options = @{FilePath = "target/release/$name.exe"; RedirectStandardOutput = $output}
        if ($name.EndsWith('-mcp')) { $options.RedirectStandardInput = $requests }
        else { $options.ArgumentList = '--json --index-status' }
        $child = Start-Process @options -WindowStyle Hidden -PassThru -Wait
        $targets += $child.Id
        if ($child.ExitCode) { throw "Failed command $name" }
        if ($name.EndsWith('-mcp')) {
            $rows = @(Get-Content $output | ForEach-Object { $_ | ConvertFrom-Json })
            if ($rows.Count -ne 4) { throw 'Missing MCP responses' }
            for ($i=0; $i -lt 4; $i++) {
                $row = $rows[$i]
                if ($row.id -ne ($i + 1) -or !$row.result -or $row.result.isError) { throw 'Tool failure' }
            }
        } else {
            $state = Get-Content $output -Raw | ConvertFrom-Json
            if (!$state -or $state.entries -or $state.volumes.Count) { throw 'Unexpected default scope' }
        }
    }
    logman query $session -ets
    if ($LASTEXITCODE) { throw 'Trace no longer active' }
} finally {
    $env:LOCALAPPDATA = $profilePath
    logman stop $session -ets
    if ($LASTEXITCODE) { throw 'Trace shutdown failed' }
}
$control = 0
$observed = 0
$events = 0
Get-WinEvent -Path $trace -Oldest | Where-Object ProviderName -eq $provider | ForEach-Object {
    $events++
    $owner = $_.ProcessId
    foreach ($item in ([xml]$_.ToXml()).Event.EventData.Data) {
        if ($item.Name -eq 'PID') { $owner = [long]$item.'#text' }
    }
    if ($owner -eq $PID -and $_.Id -eq 42) { $control++ }
    if ($owner -in $targets) { $observed++ }
}
Write-Output "ETW kernel network events=$events UDP controls=$control child events=$observed"
if (!$control -or $observed -or $targets.Count -ne 4) {
    throw 'Missing UDP control or unexpected runtime network traffic'
}
