<#
.SYNOPSIS
  Measures memory and CPU of an app's processes (works for the new echo-aide.exe and the old Echo).
.EXAMPLE
  scripts/measure.ps1 -Name EchoAide -Seconds 60
  scripts/measure.ps1 -Name 'echo-aide*' -Sidecars msedgewebview2 -Json
.PARAMETER Name      Process name(s) without .exe; wildcards allowed (old Echo: 'echo-aide*').
.PARAMETER ProcessId Only these PIDs from -Name (use when other programs share the name, e.g. the old Echo is echo.exe).
.PARAMETER Sidecars  Other process names, summed and reported separately.
.PARAMETER Seconds   CPU sampling window.
.PARAMETER Json      Print one JSON object instead of the table.
.PARAMETER LogPath   Log with a 'first-window-ms=<n>' line. Default: $env:ECHO_HOME or %LOCALAPPDATA%\EchoAide, echo.log.
#>
param(
    [string[]]$Name = @('echo'),
    [string[]]$Sidecars = @(),
    [int[]]$ProcessId = @(),
    [int]$Seconds = 60,
    [switch]$Json,
    [string]$LogPath
)

$ErrorActionPreference = 'Stop'

function Get-Group([string[]]$Names, [int[]]$OnlyIds = @()) {
    $list = @()
    foreach ($n in $Names) {
        if ([string]::IsNullOrWhiteSpace($n)) { continue }
        $list += @(Get-Process -Name $n -ErrorAction SilentlyContinue)
    }
    $list = @($list | Where-Object { $_ })
    if ($OnlyIds.Count -gt 0) { $list = @($list | Where-Object { $OnlyIds -contains $_.Id }) }
    @($list | Sort-Object Id -Unique)
}

function Get-CpuMap($procs) {
    $m = @{}
    foreach ($p in $procs) {
        try { $m[$p.Id] = $p.TotalProcessorTime.TotalSeconds } catch { }
    }
    $m
}

function Get-Memory($procs) {
    $priv = 0L; $ws = 0L
    foreach ($p in $procs) {
        try { $p.Refresh(); $priv += $p.PrivateMemorySize64; $ws += $p.WorkingSet64 } catch { }
    }
    [pscustomobject]@{ Count = @($procs).Count; PrivateMB = [math]::Round($priv / 1MB, 1); WorkingSetMB = [math]::Round($ws / 1MB, 1) }
}

$main = Get-Group $Name $ProcessId
if ($main.Count -eq 0) { Write-Error "No process named: $($Name -join ', ')"; exit 1 }
$side = Get-Group $Sidecars

$cpu0Main = Get-CpuMap $main
$cpu0Side = Get-CpuMap $side
$t0 = [Diagnostics.Stopwatch]::StartNew()
Start-Sleep -Seconds $Seconds
$wall = $t0.Elapsed.TotalSeconds

# Re-read: processes may have started or exited during the window.
$main = Get-Group $Name $ProcessId
$side = Get-Group $Sidecars
$cpu1Main = Get-CpuMap $main
$cpu1Side = Get-CpuMap $side

function Get-CpuPercent($before, $after, $wall) {
    $delta = 0.0
    foreach ($id in $after.Keys) {
        $start = if ($before.ContainsKey($id)) { $before[$id] } else { 0.0 }
        $delta += [math]::Max(0.0, $after[$id] - $start)
    }
    [math]::Round(100.0 * $delta / $wall, 2)
}

$memMain = Get-Memory $main
$memSide = Get-Memory $side

# time to first window, from the app's own log
if (-not $LogPath) {
    $home_ = if ($env:ECHO_HOME) { $env:ECHO_HOME } else { Join-Path $env:LOCALAPPDATA 'EchoAide' }
    $LogPath = Join-Path $home_ 'echo.log'
}
$firstWindow = $null
if (Test-Path $LogPath) {
    $hit = Select-String -Path $LogPath -Pattern 'first-window-ms=(\d+)' | Select-Object -Last 1
    if ($hit) { $firstWindow = [int]$hit.Matches[0].Groups[1].Value }
}

$result = [ordered]@{
    name            = $Name -join ','
    seconds         = [math]::Round($wall, 1)
    processes       = $memMain.Count
    privateMB       = $memMain.PrivateMB
    workingSetMB    = $memMain.WorkingSetMB
    cpuPercentOfOneCore = Get-CpuPercent $cpu0Main $cpu1Main $wall
    sidecars        = [ordered]@{
        names        = $Sidecars -join ','
        processes    = $memSide.Count
        privateMB    = $memSide.PrivateMB
        workingSetMB = $memSide.WorkingSetMB
        cpuPercentOfOneCore = Get-CpuPercent $cpu0Side $cpu1Side $wall
    }
    firstWindowMs   = $firstWindow
}

if ($Json) {
    $result | ConvertTo-Json -Depth 4
} else {
    $rows = @(
        [pscustomobject]@{ Group = $result.name; Procs = $memMain.Count; 'Private MB' = $memMain.PrivateMB; 'WorkingSet MB' = $memMain.WorkingSetMB; 'CPU % (1 core)' = $result.cpuPercentOfOneCore }
    )
    if ($Sidecars.Count -gt 0) {
        $rows += [pscustomobject]@{ Group = "sidecars: $($Sidecars -join ',')"; Procs = $memSide.Count; 'Private MB' = $memSide.PrivateMB; 'WorkingSet MB' = $memSide.WorkingSetMB; 'CPU % (1 core)' = $result.sidecars.cpuPercentOfOneCore }
    }
    $rows | Format-Table -AutoSize | Out-String | Write-Host
    $fw = if ($null -ne $firstWindow) { "$firstWindow ms" } else { 'n/a (no first-window-ms line in log)' }
    Write-Host "window: $([math]::Round($wall,1)) s    first window: $fw"
}
