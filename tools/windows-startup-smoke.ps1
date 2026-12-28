# Start the Windows app under different graphics settings and check each one gets its window up,
# draws a frame and quits cleanly, with no crash report. The CI runner has no GPU: Automatic starts
# D3D12 alone on Windows (no Vulkan or OpenGL driver is loaded), so the default cases run on WARP
# like the D3D12 ones.
#
# It also fails when the app is slow to show its first frame: when the median over the cases is above
# -MaxFirstFrameMs. On this runner the median was 7 to 13 seconds until the weld bead shaders of
# #35311 made it 42 to 51, and every case still passed. One slow case does not fail it.
#
# Usage: tools/windows-startup-smoke.ps1 -Exe target\ci\solidcraft.exe
param([Parameter(Mandatory = $true)][string]$Exe, [int]$MaxFirstFrameMs = 25000)
$ErrorActionPreference = 'Stop'

$cases = @(
    @{ Name = 'default (Automatic: D3D12 alone)'; Graphics = $null; Env = @{}; Args = @(); Expect = 'graphics: Dx12' },
    # The default again, after a warm start.
    @{ Name = 'default, warm'; Graphics = $null; Env = @{}; Args = @(); Expect = 'runs on its own runner' },
    @{ Name = 'saved 8x anti-aliasing'; Graphics = '{"msaa":8}'; Env = @{}; Args = @(); Expect = '(requested 8x)' },
    @{ Name = 'saved 2x, backend preference dx12'; Graphics = '{"msaa":2,"backend":"dx12"}'; Env = @{}; Args = @(); Expect = '(requested 2x)' },
    @{ Name = 'damaged graphics.json'; Graphics = '{"msaa":'; Env = @{}; Args = @(); Expect = 'SolidCraft graphics: ' },
    @{ Name = 'WGPU_BACKEND=dx12 with FXC'; Graphics = $null; Env = @{ WGPU_BACKEND = 'dx12'; WGPU_DX12_COMPILER = 'fxc' }; Args = @(); Expect = 'graphics: Dx12' },
    @{ Name = 'safe mode'; Graphics = '{"msaa":8,"backend":"vulkan"}'; Env = @{}; Args = @('--safe-mode'); Expect = 'graphics: Dx12' },
    # The graphics start-up test's child crashes, or hangs past its limit: the app still opens, on
    # the software renderer, and no crash report is written for the child.
    @{ Name = 'start-up test crashes'; Graphics = $null; Env = @{ SOLIDCRAFT_GPU_PROBE = 'always'; SOLIDCRAFT_GPU_PROBE_FAKE = 'crash' }; Args = @(); Expect = 'start-up test failed' },
    @{ Name = 'start-up test hangs'; Graphics = $null; Env = @{ SOLIDCRAFT_GPU_PROBE = 'always'; SOLIDCRAFT_GPU_PROBE_FAKE = 'hang'; SOLIDCRAFT_GPU_PROBE_TIMEOUT_MS = '2000' }; Args = @(); Expect = 'start-up test failed' },
    # Safe mode and the software renderer run on our own window runner too.
    @{ Name = 'safe mode, own runner'; Graphics = $null; Env = @{}; Args = @('--safe-mode'); Expect = 'runs on its own runner' },
    @{ Name = 'software renderer'; Graphics = $null; Env = @{ SOLIDCRAFT_RENDERER = 'cpu' }; Args = @(); Expect = 'runs on its own runner' },
    # The variable that chose eframe's window code: ignored, and the log says so.
    @{ Name = 'retired SOLIDCRAFT_WINDOW_RUNNER'; Graphics = $null; Env = @{ SOLIDCRAFT_WINDOW_RUNNER = 'eframe' }; Args = @(); Expect = 'SOLIDCRAFT_WINDOW_RUNNER is no longer used' },
    # A saved graphics API Windows doesn't have, past the start-up test: the first window fails and
    # the app starts again on the software renderer, on our own window runner.
    @{ Name = 'first window fails'; Graphics = '{"backend":"metal"}'; Env = @{ SOLIDCRAFT_GPU_PROBE = 'off' }; Args = @(); Expect = 'trying the software renderer' },
    # The device lost three times: each time a new one draws, the
    # design is unchanged, and the session ends on the software renderer (WARP here).
    @{ Name = 'device lost three times'; Graphics = $null; Env = @{}; Args = @(); Expect = 'making a new one'; Lose = 3 }
)

$failed = @()
$firstFrames = @()
$port = 47811
foreach ($case in $cases) {
    $port += 1
    $root = Join-Path $env:RUNNER_TEMP ("smoke-" + $port)
    Remove-Item -Recurse -Force $root -ErrorAction SilentlyContinue
    # The app asks Windows for the roaming folder (not %APPDATA%), so the settings go in the
    # runner's real one, emptied for each case.
    $settings = Join-Path ([Environment]::GetFolderPath('ApplicationData')) 'SolidCraft\data'
    Remove-Item -Recurse -Force $settings -ErrorAction SilentlyContinue
    $local = Join-Path $root 'local'
    $crashes = Join-Path $root 'crashes'
    New-Item -ItemType Directory -Force $settings, $local, $crashes | Out-Null
    if ($case.Graphics) { Set-Content -NoNewline -Path (Join-Path $settings 'graphics.json') -Value $case.Graphics }
    $token = -join ((1..64) | ForEach-Object { '{0:x}' -f (Get-Random -Maximum 16) })

    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = (Resolve-Path $Exe).Path
    foreach ($a in (@('--sample', '--control', "$port") + $case.Args)) { [void]$psi.ArgumentList.Add($a) }
    $psi.UseShellExecute = $false
    $psi.RedirectStandardError = $true
    $psi.RedirectStandardOutput = $true
    $psi.Environment['LOCALAPPDATA'] = $local
    $psi.Environment['SOLIDCRAFT_CRASH_DIR'] = $crashes
    $psi.Environment['SOLIDCRAFT_CONTROL_TOKEN'] = $token
    $psi.Environment.Remove('WGPU_BACKEND') | Out-Null
    $psi.Environment.Remove('WGPU_DX12_COMPILER') | Out-Null
    foreach ($k in $case.Env.Keys) { $psi.Environment[$k] = $case.Env[$k] }
    Write-Host "=== $($case.Name)"
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    $p = [System.Diagnostics.Process]::Start($psi)
    $stderr = $p.StandardError.ReadToEndAsync()
    $stdout = $p.StandardOutput.ReadToEndAsync()

    $ok = $false
    $why = ''
    try {
        $client = $null
        $deadline = (Get-Date).AddSeconds(180)
        while (-not $client -and (Get-Date) -lt $deadline -and -not $p.HasExited) {
            try { $client = New-Object System.Net.Sockets.TcpClient('127.0.0.1', $port) } catch { Start-Sleep -Milliseconds 500 }
        }
        if (-not $client) { throw "no control channel (exited: $($p.HasExited))" }
        $client.ReceiveTimeout = 120000
        $stream = $client.GetStream()
        $writer = New-Object System.IO.StreamWriter($stream)
        $writer.AutoFlush = $true
        $reader = New-Object System.IO.StreamReader($stream)
        $shot = Join-Path $root 'shot.png'
        $writer.WriteLine((@{ id = 1; token = $token; method = 'ui.screenshot'; params = @{ path = $shot } } | ConvertTo-Json -Compress))
        $reply = $reader.ReadLine()
        Write-Host "screenshot: $reply"
        if (-not ($reply -like '*"ok":true*') -or -not (Test-Path $shot)) { throw "no frame drawn: $reply" }
        # Start to the first frame on screen, for comparing startups (control channel up, then a screenshot).
        $firstFrame = $clock.ElapsedMilliseconds
        $firstFrames += $firstFrame
        Write-Host ("startup to first frame: {0} ms" -f $firstFrame)
        if ($case.Lose) {
            $script:next = 10
            $call = {
                param($method, $params)
                $script:next += 1
                $writer.WriteLine((@{ id = $script:next; method = $method; params = $params } | ConvertTo-Json -Compress))
                $reader.ReadLine()
            }
            $before = ((& $call 'document.revision' @{}) | ConvertFrom-Json).result | ConvertTo-Json -Compress
            $state = ''
            for ($i = 1; $i -le $case.Lose; $i++) {
                Write-Host "lose device ${i}: $(& $call 'ui.gpu_fixture' @{ action = 'lose_device' })"
                $until = (Get-Date).AddSeconds(90)
                do {
                    Start-Sleep -Milliseconds 500
                    # A frame drawn (a screenshot asks for one), then what it drew.
                    $null = & $call 'ui.screenshot' @{ path = $shot }
                    $state = & $call 'ui.gpu_fixture' @{ action = 'state' }
                } until ((($state -like ('*"replaced":' + $i + ',*')) -and ($state -like '*"preparing":false*') -and ($state -like '*"drawing":true*')) -or (Get-Date) -gt $until)
                Write-Host "after loss ${i}: $state"
                if (-not ($state -like ('*"replaced":' + $i + ',*'))) { throw "lost device $i was not replaced: $state" }
                if (-not ($state -like '*"drawing":true*')) { throw "the 3D view draws nothing after lost device ${i}: $state" }
                $reply = & $call 'ui.screenshot' @{ path = $shot }
                if (-not ($reply -like '*"ok":true*')) { throw "no frame after lost device ${i}: $reply" }
            }
            if (-not ($state -like '*"software":true*')) { throw "not on the software renderer after $($case.Lose) lost devices: $state" }
            $after = ((& $call 'document.revision' @{}) | ConvertFrom-Json).result | ConvertTo-Json -Compress
            if ($after -ne $before) { throw "the design changed across the lost devices: $before -> $after" }
        }
        $writer.WriteLine((@{ id = 2; method = 'app.quit'; params = @{ force = $true } } | ConvertTo-Json -Compress))
        Write-Host "quit: $($reader.ReadLine())"
        $client.Close()
        if (-not $p.WaitForExit(60000)) { throw 'did not exit after app.quit' }
        if ($p.ExitCode -ne 0) { throw ('exit code 0x{0:x}' -f $p.ExitCode) }
        $ok = $true
    } catch {
        $why = $_.Exception.Message
    } finally {
        # The whole tree: an app that started a successor (a restart after a lost device) leaves it
        # holding the output pipes, which would keep the reads below waiting for ever.
        if (-not $p.HasExited) { $p.Kill($true); $p.WaitForExit() }
        foreach ($left in @(Get-CimInstance Win32_Process -Filter "Name = 'solidcraft.exe'" -ErrorAction SilentlyContinue)) {
            Stop-Process -Id $left.ProcessId -Force -ErrorAction SilentlyContinue
            if ($ok) { $ok = $false; $why = 'a second app process was still running' }
        }
    }
    $err = if ($stderr.Wait(30000)) { $stderr.Result } else { '(the app output never ended)' }
    Write-Host $err
    if ($ok -and -not $err.Contains($case.Expect)) { $ok = $false; $why = "stderr does not say '$($case.Expect)'" }
    $all = @(Get-ChildItem -Recurse -Filter report.json $crashes -ErrorAction SilentlyContinue)
    # A lost device replaced in place is kept as a report of its own kind, to be counted; it is no crash.
    $replaced = @($all | Where-Object { (Get-Content $_.FullName -Raw) -match '"kind":\s*"device_lost_recovered"' })
    $reports = @($all | Where-Object { $replaced -notcontains $_ })
    if ($reports.Count -gt 0) {
        foreach ($r in $reports) { Get-Content $r.FullName | Write-Host }
        if ($ok) { $ok = $false; $why = 'a crash report was written' }
    }
    if ($ok -and $case.Lose -and $replaced.Count -eq 0) { $ok = $false; $why = 'the replaced device was not recorded (device_lost_recovered)' }
    if (-not $ok) {
        # The app's own log says more than its output (each graphics step it took).
        foreach ($log in @(Get-ChildItem -Recurse -Filter *.log $local -ErrorAction SilentlyContinue)) {
            Write-Host "--- $($log.FullName)"
            Get-Content $log.FullName -Tail 80 | Write-Host
        }
    }
    if ($ok) { Write-Host "PASS: $($case.Name)" } else { Write-Host "FAIL: $($case.Name): $why"; $failed += $case.Name }
}

# The watchdog (apps/solidcraft/src/watchdog.rs): a crash starts the app again by itself, and a
# quit after that ends the watchdog with exit code 0. The control channel normally turns the
# watchdog off; SOLIDCRAFT_WATCHDOG=1 keeps it on, and the crash test aborts the app on purpose.
function Connect-Control([int]$Port, [System.Diagnostics.Process]$Watchdog) {
    $deadline = (Get-Date).AddSeconds(180)
    while ((Get-Date) -lt $deadline -and -not $Watchdog.HasExited) {
        try { return New-Object System.Net.Sockets.TcpClient('127.0.0.1', $Port) } catch { Start-Sleep -Milliseconds 500 }
    }
    throw "no control channel (watchdog exited: $($Watchdog.HasExited))"
}
function Send-Line($Client, $Message) {
    $writer = New-Object System.IO.StreamWriter($Client.GetStream())
    $writer.AutoFlush = $true
    $writer.WriteLine(($Message | ConvertTo-Json -Compress -Depth 5))
    return (New-Object System.IO.StreamReader($Client.GetStream()))
}
$name = 'watchdog: a crash starts it again'
$port += 1
$root = Join-Path $env:RUNNER_TEMP ("smoke-" + $port)
Remove-Item -Recurse -Force $root -ErrorAction SilentlyContinue
$settings = Join-Path ([Environment]::GetFolderPath('ApplicationData')) 'SolidCraft\data'
Remove-Item -Recurse -Force $settings -ErrorAction SilentlyContinue
$local = Join-Path $root 'local'
$crashes = Join-Path $root 'crashes'
New-Item -ItemType Directory -Force $settings, $local, $crashes | Out-Null
$token = -join ((1..64) | ForEach-Object { '{0:x}' -f (Get-Random -Maximum 16) })
$psi = New-Object System.Diagnostics.ProcessStartInfo
$psi.FileName = (Resolve-Path $Exe).Path
foreach ($a in @('--sample', '--control', "$port")) { [void]$psi.ArgumentList.Add($a) }
$psi.UseShellExecute = $false
$psi.RedirectStandardError = $true
$psi.RedirectStandardOutput = $true
$psi.Environment['LOCALAPPDATA'] = $local
$psi.Environment['SOLIDCRAFT_CRASH_DIR'] = $crashes
$psi.Environment['SOLIDCRAFT_CONTROL_TOKEN'] = $token
$psi.Environment['SOLIDCRAFT_WATCHDOG'] = '1'
$psi.Environment['SOLIDCRAFT_CRASH_TEST'] = '1'
$psi.Environment.Remove('WGPU_BACKEND') | Out-Null
Write-Host "=== $name"
$p = [System.Diagnostics.Process]::Start($psi)
$stderr = $p.StandardError.ReadToEndAsync()
$stdout = $p.StandardOutput.ReadToEndAsync()
$ok = $false
$why = ''
try {
    $client = Connect-Control $port $p
    $client.ReceiveTimeout = 120000
    $reader = Send-Line $client @{ id = 1; token = $token; method = 'engine.execute'; params = @{ command = 'diagnostics.crash_test'; params = @{ mode = 'abort' } } }
    try { $gone = $reader.ReadLine() } catch { $gone = $null }
    $client.Close()
    Write-Host "crash test answered: $gone"
    if ($p.HasExited) { throw ('the watchdog ended with the app: exit code 0x{0:x}' -f $p.ExitCode) }
    # The same arguments, so the restarted app opens the same control port.
    $client = Connect-Control $port $p
    $client.ReceiveTimeout = 120000
    $shot = Join-Path $root 'shot.png'
    $reader = Send-Line $client @{ id = 2; token = $token; method = 'ui.screenshot'; params = @{ path = $shot } }
    $reply = $reader.ReadLine()
    Write-Host "screenshot after the restart: $reply"
    if (-not ($reply -like '*"ok":true*') -or -not (Test-Path $shot)) { throw "no frame drawn after the restart: $reply" }
    $writer = New-Object System.IO.StreamWriter($client.GetStream())
    $writer.AutoFlush = $true
    $writer.WriteLine((@{ id = 3; method = 'app.quit'; params = @{ force = $true } } | ConvertTo-Json -Compress))
    Write-Host "quit: $($reader.ReadLine())"
    $client.Close()
    if (-not $p.WaitForExit(60000)) { throw 'the watchdog did not end after app.quit' }
    if ($p.ExitCode -ne 0) { throw ('watchdog exit code 0x{0:x} after a quit' -f $p.ExitCode) }
    $ok = $true
} catch {
    $why = $_.Exception.Message
} finally {
    if (-not $p.HasExited) { $p.Kill($true); $p.WaitForExit() }
}
$err = $stderr.Result
Write-Host $err
if ($ok -and -not $err.Contains('crashed (exception 0x')) { $ok = $false; $why = "stderr does not say the watchdog saw the crash" }
$reports = @(Get-ChildItem -Recurse -Filter report.json $crashes -ErrorAction SilentlyContinue)
if ($ok -and $reports.Count -ne 1) { $ok = $false; $why = "expected the crash's one report, found $($reports.Count)" }
if ($ok) { Write-Host "PASS: $name" } else { Write-Host "FAIL: $name`: $why"; $failed += $name }

if ($firstFrames.Count -gt 0) {
    $sorted = @($firstFrames | Sort-Object)
    $median = $sorted[[int][math]::Floor(($sorted.Count - 1) / 2)]
    $line = "Startup to first frame: median $median ms over $($sorted.Count) starts ($($sorted[0]) to $($sorted[-1]) ms), limit $MaxFirstFrameMs ms"
    Write-Host $line
    if ($env:GITHUB_STEP_SUMMARY) { Add-Content -Path $env:GITHUB_STEP_SUMMARY -Value $line }
    if ($median -gt $MaxFirstFrameMs) {
        Write-Host "::error title=The app is slow to show its first frame on Windows::$line. Look for shaders or pipelines compiled before the window draws."
        $failed += "first frame (median $median ms, limit $MaxFirstFrameMs ms)"
    }
}

if ($failed.Count -gt 0) { Write-Error ("failed: " + ($failed -join ', ')) }
