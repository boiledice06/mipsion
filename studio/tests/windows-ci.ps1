$ErrorActionPreference = 'Stop'

$runtimeRoot = Join-Path ${env:ProgramFiles(x86)} 'Microsoft\EdgeWebView\Application'
$runtime = Get-ChildItem -LiteralPath $runtimeRoot -Directory |
    Where-Object Name -Match '^\d+(\.\d+){3}$' |
    Sort-Object { [version]$_.Name } -Descending | Select-Object -First 1
if (-not $runtime) { throw 'WebView2 Runtime is missing' }
$webview = Join-Path $runtime.FullName 'msedgewebview2.exe'
if (-not (Test-Path -LiteralPath $webview -PathType Leaf)) { throw 'WebView2 executable is missing' }
$driverRoot = Join-Path $env:RUNNER_TEMP 'mipsion-edge-driver'
$zip = Join-Path $env:RUNNER_TEMP 'mipsion-edge-driver.zip'
Invoke-WebRequest -Uri "https://msedgedriver.microsoft.com/$($runtime.Name)/edgedriver_win64.zip" -OutFile $zip
Expand-Archive -LiteralPath $zip -DestinationPath $driverRoot
$env:MIPSION_PROBE_NATIVE_DRIVER = Join-Path $driverRoot 'msedgedriver.exe'
$env:MIPSION_PROBE_BINARY = (Resolve-Path 'src-tauri/target/release/mipsion-studio-probe.exe').Path
$env:MIPSION_PROBE_NETWORK_MODE = 'Windows Firewall outbound deny for Studio and its WebView2 runtime'
$env:MIPSION_PROBE_ARTIFACTS = Join-Path (Get-Location) 'probe-artifacts'
New-Item -ItemType Directory -Force -Path $env:MIPSION_PROBE_ARTIFACTS | Out-Null

$ruleGroup = "MIPSion Batch 79 $([guid]::NewGuid())"
$nonLoopback = @('0.0.0.0-126.255.255.255', '128.0.0.0-255.255.255.255', '::2-ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff')
try {
    $ruleNum = 0
    foreach ($program in @($env:MIPSION_PROBE_BINARY, $webview)) {
        $ruleNum += 1
        New-NetFirewallRule -DisplayName "$ruleGroup $ruleNum" -Group $ruleGroup -Direction Outbound `
            -Action Block -Program $program -RemoteAddress $nonLoopback -Enabled True | Out-Null
    }
    $rules = @(Get-NetFirewallRule -Group $ruleGroup -PolicyStore ActiveStore)
    if ($rules.Count -ne 2 -or @($rules | Where-Object { $_.Enabled -ne 'True' }).Count) {
        throw 'The process-specific outbound deny rules are not active'
    }
    $rules | Select-Object DisplayName,Enabled,Action,Direction |
        ConvertTo-Json | Set-Content (Join-Path $env:MIPSION_PROBE_ARTIFACTS 'firewall.json')
    & $env:MIPSION_PROBE_NATIVE_DRIVER --version
    npm run test:probe
    $result = $LASTEXITCODE
} finally {
    Get-NetFirewallRule -Group $ruleGroup -ErrorAction SilentlyContinue | Remove-NetFirewallRule
}
exit $result
