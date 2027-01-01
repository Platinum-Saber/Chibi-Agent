# Build Raphael's installer: stage the app, build Raphael.exe, check nothing private got in, then
# compile packaging\raphael.iss. Output: dist\Raphael-<version>-setup.exe (+ .sha256).
#   powershell -ExecutionPolicy Bypass -File packaging\build.ps1
param(
    # Saber's sprite pack (the chibi): the pack folder; its sibling walk and dance sets come too
    [string]$SpritePack = "D:\Projects\Chibi-Agent-Project\Character Design\output\assets\chibi\casual-coat\v01",
    # Godot 4.7.2 (MIT) runs the 3D body when a VRM is added
    [string]$Godot = "X:\Godot\Godot_v4.7.2-stable_win64.exe\Godot_v4.7.2-stable_win64.exe",
    [string]$Iscc = "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
    # stage and Raphael.exe only (deploy.ps1 uses the staged app)
    [switch]$NoInstaller
)
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
$Version = (Get-Content "$Root\VERSION" | Select-Object -First 1).Trim()
$Dist = Join-Path $Root "dist"
$Stage = Join-Path $Dist "stage\Raphael"
$Work = Join-Path $Dist "build"

Write-Host "Raphael $Version" -ForegroundColor Cyan
if (Test-Path $Stage) { Remove-Item -Recurse -Force $Stage }
New-Item -ItemType Directory -Force $Stage, $Work | Out-Null

# 1. The app: tracked files only (git ls-files), minus what a user doesn't run
$skip = '^(spikes|handoffs|tools/(make_rig_template|prepare_aniya)|launcher|\.claude|native|overlay3d/native|agent-rs|cat-rs|studio-app|studio-core|sprites-core|design)(/|\.py$)|' +
        '(^|/)tests/|^(CLAUDE|DEVIATION)\.md$|^chibi\.py$|^packaging/(build|deploy)\.ps1$|(^|/)\.git'
Push-Location $Root
try {
    $files = git ls-files | Where-Object { $_ -notmatch $skip }
} finally { Pop-Location }
foreach ($f in $files) {
    $src = Join-Path $Root $f
    if (-not (Test-Path $src -PathType Leaf)) { continue }  # deleted in the working tree
    $dest = Join-Path $Stage $f
    New-Item -ItemType Directory -Force (Split-Path -Parent $dest) | Out-Null
    Copy-Item $src $dest
}
New-Item -ItemType Directory -Force "$Stage\overlay3d\models" | Out-Null
Set-Content "$Stage\overlay3d\models\README.txt" -Value @"
The five characters that ship with Raphael are credited in CHARACTERS.txt. Put your own VRMs here
too: raphael.vrm is her serious form and the "Raphael" outfit. See docs\add-3d-model.md.
"@
# The 3D characters whose licences allow passing them on (packaging\characters.json), each checked
# against its SHA256. Kept in ChibiAgent\models\characters; a missing one is downloaded from its source.
$characters = Get-Content "$Root\packaging\characters.json" -Raw | ConvertFrom-Json
$charDir = Join-Path (Split-Path $Root -Parent) "ChibiAgent\models\characters"
$credits = "The 3D characters that ship with Raphael`n"
foreach ($c in $characters) {
    $src = Join-Path $charDir "$($c.id).vrm"
    if (-not (Test-Path $src)) {
        New-Item -ItemType Directory -Force $charDir | Out-Null
        Invoke-WebRequest $c.source -OutFile $src -UseBasicParsing
    }
    if ((Get-FileHash $src -Algorithm SHA256).Hash -ne $c.sha256) { throw "$src is not the file in packaging\characters.json" }
    Copy-Item $src "$Stage\overlay3d\models\$($c.id).vrm"
    Copy-Item "$Root\packaging\characters\$($c.id).png" "$Stage\overlay3d\models\"  # its card in Studio -> Avatars
    $credits += "`n$($c.name)`n  By: $($c.author)`n  Licence: $($c.licence)`n  Source: $($c.source)`n"
}
Set-Content "$Stage\overlay3d\models\CHARACTERS.txt" -Value $credits -Encoding UTF8

# 2. Her chibi: the sprite pack and its sibling sets (no previews, zips or review notes)
$packDest = Join-Path $Stage "assets\chibi\casual-coat"
$packParent = Split-Path -Parent $SpritePack
robocopy $SpritePack (Join-Path $packDest (Split-Path -Leaf $SpritePack)) /E /NFL /NDL /NJH /NJS /XD review /XF *.html *.zip | Out-Null
foreach ($sib in Get-ChildItem $packParent -Directory | Where-Object { $_.FullName -ne $SpritePack -and
        ((Test-Path "$($_.FullName)\walk.json") -or ($_.Name -like "*dance-cycles*")) }) {
    robocopy $sib.FullName (Join-Path $packDest $sib.Name) /E /NFL /NDL /NJH /NJS /XF *.html *.zip | Out-Null
}
if ($LASTEXITCODE -ge 8) { throw "copying the sprite pack failed" }

# The characters' chibi drawings (overlay3d\tools\chibi_sprites.gd), kept in ChibiAgent\models\chibi
foreach ($c in $characters) {
    $src = Join-Path (Split-Path $Root -Parent) "ChibiAgent\models\chibi\$($c.id)\v01"
    if (-not (Test-Path "$src\expressions\neutral.png")) { throw "no chibi drawings at $src (docs\add-3d-model.md, Chibi drawings)" }
    robocopy $src "$Stage\assets\chibi\$($c.id)\v01" /E /NFL /NDL /NJH /NJS | Out-Null
    if ($LASTEXITCODE -ge 8) { throw "copying the drawings of $($c.id) failed" }
}

# 3. Tools she runs: uv (sets up Python) and Godot (the 3D body)
New-Item -ItemType Directory -Force "$Stage\bin", "$Stage\godot" | Out-Null
$uv = (Get-Command uv).Source
Copy-Item $uv "$Stage\bin\uv.exe"
Copy-Item $Godot "$Stage\godot\Godot_v4.7.2-stable_win64.exe"
Set-Content "$Stage\godot\README.txt" -Value "Godot Engine 4.7.2 (MIT licence, https://godotengine.org/license), runs Raphael's 3D body."
# Her agent (agent-rs/, Rust): bin\raphael-agent.exe, which Raphael.exe starts by default. Without cargo the
# installer has no exe and the launcher starts the Python agent instead.
$cargo = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
if (Test-Path $cargo) {
    Push-Location (Join-Path $Root "agent-rs")
    try {
        & $cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "building raphael-agent failed" }
        Copy-Item target\release\raphael-agent.exe "$Stage\bin\raphael-agent.exe"
    } finally { Pop-Location }
    # Her voice in Rust (voice-rs/): bin\raphael-voice.exe, F5's worker when [voice] f5_engine = "onnx", and
    # the whole voice process with [processes] voice = "rust". Speech to text needs CTranslate2, built by
    # build-ct2.cmd when a CUDA 12.8 tree is there ($env:CHIBI_CUDA, default ChibiAgent\cuda-12.8); without
    # it the exe has no Whisper and only the F5 worker is useful. ONNX Runtime, TensorRT and the F5 graphs
    # are not shipped (config points at them).
    Push-Location (Join-Path $Root "voice-rs")
    try {
        $cuda = if ($env:CHIBI_CUDA) { $env:CHIBI_CUDA } else { Join-Path (Split-Path $Root -Parent) "ChibiAgent\cuda-12.8" }
        if (Test-Path (Join-Path $cuda "bin\nvcc.exe")) {
            # full path: cmd.exe starts in the process's folder, not PowerShell's location
            & cmd.exe /c "`"$(Join-Path $Root 'voice-rs\build-ct2.cmd')`" `"$cuda`""
        } else {
            Write-Warning "No CUDA tree at ${cuda}: raphael-voice.exe is built without Whisper ([processes] voice = `"rust`" needs it)"
            & $cargo build --release
        }
        if ($LASTEXITCODE -ne 0) { throw "building raphael-voice failed" }
        Copy-Item target\release\raphael-voice.exe "$Stage\bin\raphael-voice.exe"
    } finally { Pop-Location }
    # The desktop cat (cat-rs/): bin\raphael-cat.exe, started by the agent with [processes] cat = true;
    # its sprite sheet ships as assets\cat\cat.png (and is built into the exe as a fallback).
    Push-Location (Join-Path $Root "cat-rs")
    try {
        & $cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "building raphael-cat failed" }
        Copy-Item target\release\raphael-cat.exe "$Stage\bin\raphael-cat.exe"
    } finally { Pop-Location }
    # Webcam gestures (vision-rs/): bin\raphael-vision.exe, started by the agent only while the camera is on.
    # Its two MediaPipe hand models (opencv_zoo, Apache-2.0, 8 MB) ship in models\vision when present in
    # ChibiAgent\models\vision; ONNX Runtime is the voice's (config points at it).
    Push-Location (Join-Path $Root "vision-rs")
    try {
        & $cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "building raphael-vision failed" }
        Copy-Item target\release\raphael-vision.exe "$Stage\bin\raphael-vision.exe"
    } finally { Pop-Location }
    $visionModels = Join-Path (Split-Path $Root -Parent) "ChibiAgent\models\vision"
    if (Test-Path (Join-Path $visionModels "palm_detection_mediapipe_2023feb.onnx")) {
        New-Item -ItemType Directory -Force "$Stage\models\vision" | Out-Null
        Copy-Item (Join-Path $visionModels "*.onnx") "$Stage\models\vision\"
        Set-Content "$Stage\models\vision\NOTICE.txt" -Value "palm_detection_mediapipe_2023feb.onnx and handpose_estimation_mediapipe_2023feb.onnx: MediaPipe hand models converted by OpenCV Zoo (https://github.com/opencv/opencv_zoo), Apache License 2.0."
    } else {
        Write-Warning "No hand models in ${visionModels}: raphael-vision needs [vision] models_dir"
    }
    # Raphael Studio (studio-app/, Tauri + WebView2): bin\raphael-studio.exe, opened by the cat's double-click.
    # Its page (TypeScript, Splat to Model's panels) is built with npm first and embedded in the exe.
    Push-Location (Join-Path $Root "studio-app")
    try {
        if (-not (Test-Path node_modules)) { & npm ci --prefer-offline --no-audit --no-fund; if ($LASTEXITCODE -ne 0) { throw "npm ci for the studio failed" } }
        & npm run build
        if ($LASTEXITCODE -ne 0) { throw "building the studio's page failed" }
        Push-Location src-tauri
        try {
            & $cargo build --release --features custom-protocol
            if ($LASTEXITCODE -ne 0) { throw "building raphael-studio failed" }
            Copy-Item target\release\raphael-studio.exe "$Stage\bin\raphael-studio.exe"
        } finally { Pop-Location }
    } finally { Pop-Location }
} else {
    Write-Warning "No cargo ($cargo): the installer has no Rust agent, so Raphael runs the Python agent"
}

# 4. Nothing private: her cloned voice, any VRM but the ones in characters.json (rurune's licence),
#    Blender files, Mixamo takes, fonts (not ours to ship), Live2D samples
$shipped = $characters | ForEach-Object { "$Stage\overlay3d\models\$($_.id).vrm" }
$bad = Get-ChildItem $Stage -Recurse -File | Where-Object { $_.FullName -notin $shipped } | Where-Object {
    $_.Extension -in ".vrm", ".blend", ".blend1", ".otf", ".ttf", ".moc3", ".fbx", ".safetensors", ".pt" -or
    $_.Name -match '^(voice_|ref_)\w*\.(wav|txt)$' -or $_.FullName -match '\\overlay3d\\(anims|models\\avatars)\\'
}
if ($bad) { throw "private files in the build:`n$($bad.FullName -join "`n")" }

# 5. Raphael.exe: the launcher (launcher/, Rust): setup when needed, then the agent. The icon and
#    version block come from assets\icon and VERSION (launcher/build.rs).
if (-not (Test-Path $cargo)) { throw "No cargo ($cargo): Raphael.exe is built with Rust (rustup.rs)" }
Push-Location (Join-Path $Root "launcher")
try {
    & $cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "building Raphael.exe failed" }
    Copy-Item target\release\Raphael.exe "$Stage\Raphael.exe"
} finally { Pop-Location }

# 6. The installer
if ($NoInstaller) { Write-Host "Staged $Stage" -ForegroundColor Green; exit 0 }
& $Iscc /Q "/DVersion=$Version" "/DStage=$Stage" "/DOut=$Dist" "$Root\packaging\raphael.iss"
if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed" }
$setup = Join-Path $Dist "Raphael-$Version-setup.exe"
$hash = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLower()
Set-Content "$setup.sha256" -Value "$hash  Raphael-$Version-setup.exe"
$mb = [math]::Round((Get-Item $setup).Length / 1MB, 1)
Write-Host "Built $setup ($mb MB)`nSHA256 $hash" -ForegroundColor Green
