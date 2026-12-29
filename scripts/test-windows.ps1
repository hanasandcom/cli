# Run only on disposable Windows runners. Exercises the published release.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'Use a disposable runner' }
$version = (Get-Content Cargo.toml | Select-String '^version = "(.+)"').Matches[0].Groups[1].Value
$env:HANASAND_AUTO_UPDATE = '0'
$env:HANASAND_NO_START = '1'
$env:Path = "$PSHOME;$env:SystemRoot\System32;$env:SystemRoot"
$env:LOCALAPPDATA = Join-Path $env:RUNNER_TEMP 'Profile with spaces'
$env:APPDATA = $env:LOCALAPPDATA
$env:NO_COLOR = '1'
$ProgressPreference = 'SilentlyContinue'
# Main is pushed before the signed files are published. Wait for the exact
# release, and fail if publication stalls or a newer version supersedes it.
$deadline = [DateTime]::UtcNow.AddMinutes(12)
do {
    $manifest = Invoke-RestMethod -UseBasicParsing -TimeoutSec 30 -Headers @{ 'Cache-Control' = 'no-cache' } https://hanasand.com/cli-releases/latest.json
    if ($version -eq $manifest.version) { break }
    if ([version]$manifest.version -gt [version]$version -or [DateTime]::UtcNow -ge $deadline) {
        throw "Expected release $version, received $($manifest.version)"
    }
    Write-Host "Waiting for publication of $version (currently $($manifest.version))"
    Start-Sleep -Seconds 15
} while ($true)
$installer = Get-Content install.ps1 -Raw
$installer = $installer.Replace('@VERSION@', $version)
foreach ($cpu in 'arm64','amd64') {
    $hash = $manifest.assets."hanasand-windows-$cpu.exe".sha256
    if ($hash -notmatch '^[0-9a-f]{64}$') { throw 'Bad hash' }
    $installer = $installer.Replace("@windows-$cpu@", $hash)
}
$live = (Invoke-WebRequest -UseBasicParsing https://hanasand.com/install.ps1).Content
if ($live -is [byte[]]) { $live = [Text.Encoding]::UTF8.GetString($live) }
if ($live.Replace([string][char]13,'').Trim() -cne $installer.Replace([string][char]13,'').Trim()) { throw 'Installer mismatch' }
Set-Location $env:RUNNER_TEMP
foreach ($pass in 1,2) {
    Invoke-Expression $installer
    if ((hanasand --version) -ne $version -or (chat --version) -ne $version) { throw 'Launch failed' }
    Write-Host "Install $pass passed on $env:PROCESSOR_ARCHITECTURE"
}
$binary = (Get-Command hanasand.exe).Source
$cpu = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64' -or $env:PROCESSOR_ARCHITEW6432 -eq 'ARM64') { 'arm64' } else { 'amd64' }
if ((Get-FileHash $binary).Hash -ne $manifest.assets."hanasand-windows-$cpu.exe".sha256) { throw 'Wrong binary' }
$listener = New-Object Net.HttpListener
$env:HANASAND_LOCAL_PORT = '19661'
$listener.Prefixes.Add('http://127.0.0.1:19661/')
$listener.Start()
try {
    $psi = New-Object Diagnostics.ProcessStartInfo
    $psi.FileName = $binary
    $psi.Arguments = 'offline ollama sample -p fixture'
    $psi.WorkingDirectory = $PWD.Path
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $process = [Diagnostics.Process]::Start($psi)
    $stdout = $process.StandardOutput.ReadToEndAsync()
    $stderr = $process.StandardError.ReadToEndAsync()
    $turn = 0
    $answers = @(
        '{"action":"create","path":"sample.txt","content":"before"}',
        '{"action":"edit","path":"sample.txt","old":"before","content":"after"}',
        '{"action":"read","path":"sample.txt"}',
        '{"action":"run","command":"Get-Content sample.txt | Set-Content copied.txt"}',
        '{"action":"delete","path":"sample.txt"}',
        'passed'
    )
    while ($turn -lt $answers.Count) {
        $next = $listener.GetContextAsync()
        $deadline = [DateTime]::UtcNow.AddSeconds(90)
        while (!$next.Wait(500)) {
            if ($process.HasExited) { throw "Exit $($process.ExitCode) at turn $turn $($stderr.Result)" }
            if ([DateTime]::UtcNow -ge $deadline) { throw "Timeout on turn $turn" }
        }
        $ctx = $next.Result
        $request = (New-Object IO.StreamReader($ctx.Request.InputStream)).ReadToEnd() | ConvertFrom-Json
        if ($ctx.Request.Url.AbsolutePath -eq '/api/show') {
            $data = '{"model_info":{}}'
            $ctx.Response.ContentType = 'application/json'
        } else {
            if ($turn -eq 3 -and $request.messages[-1].content -notmatch 'after') { throw 'Read failed' }
            $delta = @{choices=@(@{delta=@{content=$answers[$turn]};finish_reason="stop"})} | ConvertTo-Json -Depth 6 -Compress
            $data = "data: $delta" + [Environment]::NewLine * 2 + 'data: [DONE]' + [Environment]::NewLine * 2
            $ctx.Response.ContentType = 'text/event-stream'
            $turn++
        }
        $bytes = [Text.Encoding]::UTF8.GetBytes($data)
        $ctx.Response.ContentLength64 = $bytes.Length
        $ctx.Response.OutputStream.Write($bytes,0,$bytes.Length)
        $ctx.Response.Close()
    }
    if (!$process.WaitForExit(20000) -or $process.ExitCode -ne 0) { throw "Run failed $($process.ExitCode) $($stderr.Result)" }
    if ($stdout.Result.Trim() -ne 'passed' -or (Test-Path sample.txt) -or (Get-Content copied.txt) -ne 'after') { throw 'Action failed' }
    Write-Host 'Streaming, autonomous file actions and PowerShell passed'
} finally {
    $listener.Close()
}
