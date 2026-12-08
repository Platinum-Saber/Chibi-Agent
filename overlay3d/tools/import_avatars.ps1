# Convert the first personas of every Rise of Eros family (GAA's studio export) into VRM avatars for
# Raphael: overlay3d\models\avatars\<id>.vrm + <id>.jpg (portrait) + <id>.png (icon), and
# avatars.json, which the overlay (outfits.py) and Raphael Studio's Avatars tab read.
# Personal use only: the files stay out of git and out of release builds (overlay3d/README.md -> Avatars).
#
#   powershell -File overlay3d\tools\import_avatars.ps1 [-PerFamily 4] [-Only pc_a01_hd,...] [-Force]
param(
    [string]$Library = "D:\Projects\Game Asset Analysis\workspace\rise_of_eros\studio",
    [int]$PerFamily = 4,
    [string[]]$Only = @(),
    [int]$Parallel = 3,
    [string]$Blender = "X:\Blender\blender.exe",
    [switch]$Force
)
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$Out = Join-Path $Root "overlay3d\models\avatars"
$Script = Join-Path $PSScriptRoot "import_avatar.py"
$Logs = Join-Path $Out "logs"
New-Item -ItemType Directory -Force $Out, $Logs | Out-Null

# The roster: per family (pc_a, pc_b, ...) its first exported personas, in the game's order.
$index = Get-Content (Join-Path $Library "index.json") -Raw | ConvertFrom-Json
$picked = @()
foreach ($c in $index.characters) {
    if (-not $c.personas) { continue }
    $family = $c.id.Substring(0, 4)
    $n = 0
    foreach ($p in $c.personas) {
        if ($n -ge $PerFamily) { break }
        if (-not $p.exported -or -not (Test-Path (Join-Path $Library "$($p.id)\studio.json"))) { continue }
        $n++
        $picked += [pscustomobject]@{ id = $p.id; family = $family; character = $c.name; persona = $p.name; order = $n }
    }
}
$convert = if ($Only) { $picked | Where-Object { $Only -contains $_.id } } else { $picked }  # the manifest keeps them all
Write-Host "== $(@($convert).Count) of $($picked.Count) avatars from $Library" -ForegroundColor Cyan

# Convert (Blender, $Parallel at a time); an existing VRM is kept unless -Force.
$running = @()
foreach ($p in $convert) {
    $vrm = Join-Path $Out "$($p.id).vrm"
    if ((Test-Path $vrm) -and -not $Force) { continue }
    while (($running | Where-Object { -not $_.HasExited }).Count -ge $Parallel) { Start-Sleep -Milliseconds 500 }
    Write-Host "  converting $($p.id) ($($p.character) · $($p.persona))"
    $running += Start-Process $Blender -PassThru -WindowStyle Hidden `
        -RedirectStandardOutput (Join-Path $Logs "$($p.id).log") -RedirectStandardError (Join-Path $Logs "$($p.id).err") `
        -ArgumentList "-b", "--factory-startup", "--python", "`"$Script`"", "--", "`"$(Join-Path $Library $p.id)`"", "`"$vrm`""
}
$running | ForEach-Object { $_.WaitForExit() }

# Manifest: what converted, with the check line's height.
$avatars = @()
foreach ($p in $picked) {
    $vrm = Join-Path $Out "$($p.id).vrm"
    $log = Join-Path $Logs "$($p.id).log"
    if (-not (Test-Path $vrm)) { Write-Warning "$($p.id): no VRM (see $log)"; continue }
    $check = if (Test-Path $log) { Select-String -Path $log -Pattern "^AVATAR check" | Select-Object -Last 1 } else { $null }
    if ($check -and $check.Line -notmatch "missing_humanoid=none") { Write-Warning "$($p.id): $($check.Line)" }
    $height = if ($check -and $check.Line -match "height_m=([\d.]+)") { [double]$Matches[1] } else { $null }
    foreach ($pair in @(@("portrait.jpg", "jpg"), @("icon.png", "png"))) {
        $src = Join-Path $Library "$($p.id)\$($pair[0])"
        if (Test-Path $src) { Copy-Item $src (Join-Path $Out "$($p.id).$($pair[1])") -Force }
    }
    $avatars += [ordered]@{
        id = $p.id; family = $p.family; character = $p.character; persona = $p.persona; order = $p.order
        vrm = "$($p.id).vrm"; portrait = "$($p.id).jpg"; icon = "$($p.id).png"; height_m = $height
    }
}
$manifest = [ordered]@{ schema = 1; source = "rise_of_eros"; generated = (Get-Date -Format s); avatars = $avatars }
$manifest | ConvertTo-Json -Depth 4 | Set-Content (Join-Path $Out "avatars.json") -Encoding utf8
Write-Host "== $($avatars.Count) avatars in $Out\avatars.json" -ForegroundColor Green
