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

# Exercise the published product under its original name. Keep the empty-scope
# fixture above away from v0.2, where it would grant every fixed drive.
if (Get-PSDrive Z -ErrorAction SilentlyContinue) { throw 'Expected an unused Z drive' }
$legacyDir = Join-Path $env:RUNNER_TEMP 'legacy-app'
$legacy = Join-Path $env:RUNNER_TEMP 'legacy-setup.exe'
$legacyApp = Join-Path $legacyDir 'local-context-engine-desktop.exe'
$url = 'https://github.com/styayur/AnamaAura/releases/download/v0.2.0/local-context-engine-desktop-v0.2.0-setup.exe'
Invoke-WebRequest -UseBasicParsing $url -OutFile $legacy
if ((Get-FileHash $legacy).Hash -ne '3bb17e609f38a84e74921b5b22a1c9a11b6bda18c794741c8b4fb4dd4def413f') {
    throw 'Unrecognized v0.2 installer'
}
function Invoke-Setup([string] $Path, [string] $Arguments) {
    $child = Start-Process -FilePath $Path -ArgumentList $Arguments -WindowStyle Hidden -PassThru
    if (!$child.WaitForExit(120000) -or $child.ExitCode) { throw "Setup failed for $Path" }
}
function Test-InstalledSearch([string] $Path) {
    $desktop = Start-Process -FilePath $Path -WindowStyle Hidden -PassThru
    $ready = $false
    try {
        for ($attempt = 0; $attempt -lt 45; $attempt++) {
            Start-Sleep -Seconds 1
            $desktop.Refresh()
            if ($desktop.HasExited) { throw 'Unexpected exit' }
            if (!$desktop.MainWindowHandle) { continue }
            $root = [System.Windows.Automation.AutomationElement]::FromHandle($desktop.MainWindowHandle)
            $children = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
            foreach ($field in $children) {
                if ($field.Current.ControlType -eq [System.Windows.Automation.ControlType]::Edit -and
                    $field.Current.BoundingRectangle.Width -gt 50) { $ready = $true; break }
            }
            if ($ready) { break }
        }
        if (!$ready) { throw "Missing rendered input in $Path" }
    } finally {
        if (!$desktop.HasExited) { $null = $desktop.CloseMainWindow() }
    }
    if (!$desktop.WaitForExit(30000)) { throw 'Installed app did not close' }
}
function Test-Profile {
    if ((Get-FileHash $settings).Hash -ne $preferences -or (Get-FileHash $usage).Hash -ne $history) {
        throw 'Migration changed settings or usage'
    }
}
$usage = Join-Path $profileDir 'usage.json'
'{"language":"zh-cn","resultLimit":37,"indexedDrives":["Z"],"indexBackend":"scan"}' | Set-Content -Encoding ascii $settings
'{"entries":{"demo":{"entity_id":"demo","query":"test","selection_count":2,"last_selected_ms":1}},"max_entries":2048}' | Set-Content -Encoding ascii $usage
$preferences = (Get-FileHash $settings).Hash
$history = (Get-FileHash $usage).Hash
$legacyFailures = [Collections.Generic.List[string]]::new()
function Test-LegacyLaunch {
    Test-Profile
    $backup = [IO.File]::ReadAllBytes($settings)
    $restore = $false
    try {
        # v0.2 serializes zh-cn but its JS dictionary requires zh-CN. Exercise
        # the documented recovery with a temporary copy of the preferences.
        try { Test-InstalledSearch $legacyApp; Test-Profile }
        catch {
            if ($_.Exception.Message -ne "Missing rendered input in $legacyApp") { throw }
            Write-Warning "FAIL v0.2 with unchanged zh-cn preferences. Testing system locale recovery."
            $legacyFailures.Add($_.Exception.Message)
            Test-Profile
            $reviewed = Get-Content -Raw $settings | ConvertFrom-Json
            $reviewed.language = 'system'
            $restore = $true
            $reviewed | ConvertTo-Json | Set-Content -Encoding ascii $settings
            $reviewedHash = (Get-FileHash $settings).Hash
            Test-InstalledSearch $legacyApp
            if ((Get-FileHash $settings).Hash -ne $reviewedHash) { throw 'Legacy settings modified' }
        }
        if ((Get-FileHash $usage).Hash -ne $history) { throw 'Legacy launch modified usage' }
    } finally {
        if ($restore) { [IO.File]::WriteAllBytes($settings, $backup) }
    }
    Test-Profile
}
Invoke-Setup $legacy "/S /D=$legacyDir"
Test-LegacyLaunch
Test-Profile
Invoke-Setup $bundle[0].FullName "/S /D=$installDir"
Test-InstalledSearch "$installDir\anamaaura-desktop.exe"
Test-Profile
Invoke-Setup "$installDir\uninstall.exe" '/S'
Start-Sleep -Seconds 4
if (Test-Path "$installDir\anamaaura-desktop.exe") { throw 'Upgrade removal failed' }
Test-Profile
Test-LegacyLaunch
Invoke-Setup "$legacyDir\uninstall.exe" '/S'
Start-Sleep -Seconds 4
if (Test-Path $legacyApp) { throw 'Legacy removal failed' }
Test-Profile
Write-Output 'Finished published v0.2 side-by-side upgrade, rollback and removal. Check legacy rendering warnings separately.'
if ($legacyFailures.Count) { throw ($legacyFailures -join ', ') }
