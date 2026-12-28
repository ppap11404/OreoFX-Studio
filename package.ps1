# SPDX-License-Identifier: GPL-3.0-only

param([string]$VerifiedFrames="test-output")
$ErrorActionPreference = "Stop"
Set-Location -LiteralPath $PSScriptRoot
$version = "6.0.0"
$name = "Oreo-Workbench-v$version-win64"
$root = Join-Path $PSScriptRoot "dist/$name"
$exe = Get-Item -LiteralPath "target/release/oreofx-studio.exe"
if ($exe.VersionInfo.ProductVersion -ne $version) { throw "Unexpected application version." }
if ((Test-Path -LiteralPath $root) -or (Test-Path -LiteralPath "dist/$name.zip")) {throw "Choose an empty release folder to avoid bundling user files."}
$mcp = Get-Item -LiteralPath "target/release/oreofx-mcp.exe"
if ($mcp.VersionInfo.ProductVersion -ne $version) {throw "Unexpected MCP version."}
$examples = Join-Path $root "Examples"
New-Item -ItemType Directory -Path $examples -Force | Out-Null
Copy-Item -LiteralPath $exe.FullName -Destination (Join-Path $root 'Oreo-Workbench.exe')
Copy-Item -LiteralPath $mcp.FullName -Destination (Join-Path $root 'OreoFX-MCP.exe')
New-Item -ItemType Directory -Path (Join-Path $root "AI-Workspace") -Force | Out-Null
foreach ($folder in "MCP","Skills","docs") {
    Copy-Item -LiteralPath $folder -Destination $root -Recurse
}
$toolList = & $mcp.FullName --tools
if ($LASTEXITCODE -ne 0) { throw "MCP schema generation failed." }
$tools = $toolList | ConvertFrom-Json
if ($tools.Count -ne 136 -or ($tools.name | Sort-Object -Unique).Count -ne 136) { throw "Unexpected MCP tool catalog." }
[System.IO.File]::WriteAllText((Join-Path $root 'MCP/tools.json'), $toolList, [System.Text.UTF8Encoding]::new($false))
Copy-Item -LiteralPath README.md -Destination (Join-Path $root 'README.txt')
Copy-Item -LiteralPath LICENSE -Destination (Join-Path $root 'LICENSE')
foreach ($index in 1..6) {
    $stem = 'FX_{0:00}' -f $index
    foreach ($ext in 'json','png') {
        Copy-Item -LiteralPath (Join-Path $VerifiedFrames "$stem.$ext") -Destination $examples
    }
}
foreach ($ext in 'json','png') {
    Copy-Item -LiteralPath (Join-Path $VerifiedFrames "long.$ext") -Destination (Join-Path $examples "Long-320.$ext")
}
foreach ($asset in @('Directional.json','Wall.json','Node-motion.json','Node-motion.png','Baked-motion.json','Baked-motion.png','directions.png','deform.abc','travel.glb')) {
    Copy-Item -LiteralPath (Join-Path "test-output" $asset) -Destination $examples
}
Copy-Item -LiteralPath "tests/wall.obj" -Destination $examples
Copy-Item -LiteralPath "examples/scripts" -Destination $examples -Recurse
Copy-Item -LiteralPath "examples/Studio3" -Destination $examples -Recurse
Copy-Item -LiteralPath "examples/Workbench" -Destination $examples -Recurse
$credits = Join-Path $root "Licenses"
New-Item -ItemType Directory -Path $credits -Force | Out-Null
Copy-Item -LiteralPath "assets/motion/KinemIQ.txt" -Destination $credits
foreach ($example in "IonBloom","StormBank","Crown61","Mist91","WhiteSurge","GroundSurge","ChronoOrb","EmberDrift","CrownStorm","ChronoGate","Vortex","Splash","Underwater","Stream","JetMist") {
    Copy-Item -LiteralPath "examples/$example.json" -Destination $examples
}
$checks = Join-Path $root "tools/oreo-game-test"
New-Item -ItemType Directory -Path $checks -Force | Out-Null
Copy-Item -LiteralPath 'tools/oreo-game-test/Test-OreoFXWater.ps1' -Destination $checks
$files = Get-ChildItem -LiteralPath $root -File -Recurse | Where-Object { $_.Name -ne "SHA256.txt" }
$files | Sort-Object FullName | ForEach-Object {
    $hash = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash
    '{0}  {1}' -f $hash, $_.FullName.Substring($root.Length+1)
} | Set-Content -LiteralPath (Join-Path $root 'SHA256.txt') -Encoding ascii
Compress-Archive -LiteralPath $root -DestinationPath "dist/$name.zip"
Get-FileHash -LiteralPath "dist/$name.zip", (Join-Path $root 'Oreo-Workbench.exe') | Format-List
