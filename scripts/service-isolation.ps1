# Run only while the SCM service is online in the disposable CI job.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Requires an isolated hosted runner'
}
# Run the access checks with an actual standard-user token. The hosted runner
# can execute non-interactively without a second interactive desktop.
Add-Type -TypeDefinition @"
using System;
using System.IO;
using System.IO.Pipes;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Security.Principal;
using Microsoft.Win32.SafeHandles;

public static class ScopeTest {
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool LogonUser(string user, string domain, string password,
        int type, int provider, out SafeAccessTokenHandle token);

    public static void Check(string user, string password, string sid, string path) {
        SafeAccessTokenHandle token;
        if (!LogonUser(user, ".", password, 2, 0, out token))
            throw new Win32Exception(Marshal.GetLastWin32Error());
        using (token) {
            WindowsIdentity.RunImpersonated(token, () => {
                using var id = WindowsIdentity.GetCurrent();
                if (id.User.Value != sid ||
                    new WindowsPrincipal(id).IsInRole(WindowsBuiltInRole.Administrator))
                    throw new Exception("Expected separate standard account");
                using var pipe = new NamedPipeClientStream(".", "localsearch-index-v1", PipeDirection.InOut);
                try {
                    pipe.Connect(5000);
                    throw new Exception("Unexpected pipe access");
                } catch (UnauthorizedAccessException) {}
                try {
                    using var stream = File.OpenRead(path);
                    throw new Exception("Unexpected cache access");
                } catch (UnauthorizedAccessException) {}
            });
        }
    }
}
"@
$name = 'AuraAclProbe'
$secret = ConvertTo-SecureString ("Aa1!" + [guid]::NewGuid().ToString('N')) -AsPlainText -Force
$account = New-LocalUser -Name $name -Password $secret
try {
    $cache = Join-Path $env:LOCALAPPDATA 'LocalContextEngine'
    $null = New-Item -ItemType Directory -Force $cache
    $fixture = Join-Path $cache 'acl-probe.lce-index'
    $null = New-Item -ItemType File -Path $fixture -Value 'fixture'
    if ([IO.File]::ReadAllText($fixture) -ne 'fixture') { throw 'Unreadable positive control' }
    $credential = [pscredential]::new($name, $secret)
    [ScopeTest]::Check($name, $credential.GetNetworkCredential().Password, $account.SID.Value, $fixture)
    Write-Output 'SCM pipe and user cache fixture denied a separate standard account'
} finally {
    Remove-LocalUser -SID $account.SID
}
