# Run only while the SCM service is online in the disposable CI job.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Requires an isolated hosted runner'
}
$name = 'AuraAclProbe'
$secret = ConvertTo-SecureString ("Aa1!" + [guid]::NewGuid().ToString('N')) -AsPlainText -Force
$account = New-LocalUser -Name $name -Password $secret
try {
    $credential = [pscredential]::new("$env:COMPUTERNAME\$name", $secret)
    # Only an explicit access denial counts. A missing server, bad credentials,
    # timeout or accidental elevation must fail the probe.
    $probe = {
        $ErrorActionPreference = 'Stop'
        $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
        if ($identity.User.Value -ne 'EXPECTED_SID') { exit 11 }
        if ([Security.Principal.WindowsPrincipal]::new($identity).IsInRole(
            [Security.Principal.WindowsBuiltInRole]::Administrator)) { exit 12 }
        $client = [IO.Pipes.NamedPipeClientStream]::new('.', 'localsearch-index-v1', 'InOut')
        try { $client.Connect(5000); exit 13 }
        catch [UnauthorizedAccessException] { exit 0 }
        finally { $client.Dispose() }
    }
    $code = $probe.ToString().Replace('EXPECTED_SID', $account.SID.Value)
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($code))
    $process = Start-Process powershell.exe -Credential $credential -WorkingDirectory $env:SystemRoot -WindowStyle Hidden -PassThru -ArgumentList "-NoProfile -NonInteractive -EncodedCommand $encoded"
    if (!$process.WaitForExit(30000) -or $process.ExitCode -ne 0) {
        throw "Cross-account pipe check failed with $($process.ExitCode)"
    }
    Write-Output 'SCM pipe denied a separate standard account'
} finally {
    Remove-LocalUser -SID $account.SID
}
