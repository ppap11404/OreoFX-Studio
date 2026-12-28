# SPDX-License-Identifier: GPL-3.0-only
# Offline smoke test. The Studio host reads its approved Solo configuration.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Workspace,
    [string]$Mcp = (Join-Path $PSScriptRoot '..\..\OreoFX-MCP.exe'),
    [ValidatePattern('^[A-Za-z0-9_-]{1,64}$')][string[]]$Clips = @('Splash','Underwater','Stream'),
    [ValidateRange(0,359)][int[]]$LastFrames = @(73,84,88),
    [ValidateRange(1,8)][int]$Divisor = 4,
    [switch]$SkipPerformance
)

$ErrorActionPreference = 'Stop'
$root = (Get-Item -LiteralPath $Workspace).FullName
$program = Get-Item -LiteralPath $Mcp
if (!$program.PSIsContainer -and $program.Name -ieq 'OreoFX-MCP.exe' -and $Clips.Count -eq $LastFrames.Count -and $Clips.Count -in 1..8) {
    $program = $program.FullName
} else { throw 'Specify the installed OreoFX-MCP.exe and one last frame per clip.' }
$check = & $program --call game_test_info --root $root | ConvertFrom-Json
if ($LASTEXITCODE -ne 0 -or !$check.available) {
    throw "Solo unavailable or busy. $($check.reason)"
}
$id = [Guid]::NewGuid().ToString('N')
$steps = for ($i = 0; $i -lt $Clips.Count; $i++) {
    $name = $Clips[$i]
    $end = $LastFrames[$i]
    $frames = @(0,6,14,22,33,52,$end | Where-Object { $_ -le $end } | Sort-Object -Unique)
    @{name='effect_game_test';arguments=@{
        path="$name/$name.png";out="$name/Game-$id";terrain='water';mount='cell'
        frames=$frames;divisor=$Divisor;performance=(!$SkipPerformance)
    }}
}
# --batch accepts only a workspace-local file. Never overwrite an existing plan.
$plan = Join-Path $root "OreoFX-water-$id.json"
$file = [IO.File]::Open($plan,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write)
try {
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes((ConvertTo-Json -InputObject @($steps) -Depth 6))
        $file.Write($bytes,0,$bytes.Length)
    } finally { $file.Dispose() }
    $jobs = & $program --batch $plan --root $root | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw 'Solo test failed. Review its archived engine log.' }
    foreach ($job in $jobs) {
        [PSCustomObject]@{Clip=$job.source;Valid=$job.valid;Report=$job.report
            Screen=$job.results[0].screenshot;FPS=$job.results[0].present_fps;Issues=$job.issues}
    }
    if (@($jobs).Count -ne $Clips.Count -or @($jobs | Where-Object { !$_.valid }).Count) {
        throw 'One or more game checks need inspection.'
    }
} finally {
    Remove-Item -LiteralPath $plan -Force
}
