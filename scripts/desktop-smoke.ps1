# Requires a clean, disposable hosted worker.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Use the disposable Windows acceptance job'
}
$installDir = Join-Path $env:RUNNER_TEMP 'aura-app'
$profileDir = Join-Path $env:LOCALAPPDATA 'LocalContextEngine'
$settings = Join-Path $profileDir 'settings.json'
if (Test-Path -LiteralPath $settings) { throw 'Expected a clean profile' }
New-Item -ItemType Directory -Force -Path $profileDir | Out-Null
'{"language":"zh-cn","resultLimit":37,"indexedDrives":[]}' | Set-Content -Encoding ascii $settings
$original = (Get-FileHash -LiteralPath $settings).Hash
$bundle = @(Get-ChildItem target/release/bundle/nsis -Filter '*setup.exe')
if ($bundle.Count -ne 1) { throw 'Expected one new installer' }
$setup = Start-Process -FilePath $bundle[0].FullName -ArgumentList "/S /D=$installDir" -WindowStyle Hidden -PassThru
if (!$setup.WaitForExit(120000) -or $setup.ExitCode) { throw 'Install failed' }
Add-Type -AssemblyName WindowsBase, UIAutomationClient, UIAutomationTypes
$app = Start-Process -FilePath "$installDir\anamaaura-desktop.exe" -WindowStyle Hidden -PassThru
try {
    $translated = $false
    $inputReady = $false
    for ($attempt = 0; $attempt -lt 45; $attempt++) {
        Start-Sleep -Seconds 1
        $app.Refresh()
        if ($app.HasExited) { throw 'Early desktop exit' }
        if (!$app.MainWindowHandle) { continue }
        $window = [System.Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle)
        $children = $window.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
        foreach ($child in $children) {
            if ($child.Current.Name -eq ([string][char]0x5DE5 + [char]0x7A0B)) { $translated = $true }
            if ($child.Current.ControlType -eq [System.Windows.Automation.ControlType]::Edit -and $child.Current.BoundingRectangle.Width -gt 50) { $inputReady = $true }
        }
        if ($translated -and $inputReady) { break }
    }
    if (!$translated -or !$inputReady) { throw "Missing localized project tab ($translated) or search field ($inputReady)" }
} finally {
    if (!$app.HasExited) { $null = $app.CloseMainWindow() }
}
if (!$app.WaitForExit(30000)) { throw 'Desktop did not close' }
$uninstaller = Start-Process -FilePath "$installDir\uninstall.exe" -ArgumentList '/S' -WindowStyle Hidden -PassThru
if (!$uninstaller.WaitForExit(120000) -or $uninstaller.ExitCode) { throw 'Uninstaller failed' }
Start-Sleep -Seconds 4
if (Test-Path "$installDir\anamaaura-desktop.exe") { throw 'Desktop removal failed' }
if ((Get-FileHash -LiteralPath $settings).Hash -ne $original) { throw 'Preferences silently changed' }
Write-Output 'Verified clean install, settings compatibility, and WebView2 controls and removal'
