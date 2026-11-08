# Godot renderer CPU, off-screen at her overlay size (doesn't touch the running Raphael).
#   powershell -File spikes\perf\bench_godot_cpu.ps1 [-Project <overlay3d dir>] [-Extra "--no-springs"]
param([string]$Project = "D:\Projects\Chibi-Agent-Project\Deployments\Raphael\overlay3d",
      [string]$Model = "res://models/raphael.vrm", [string]$Clip = "Idle", [int]$Seconds = 30, [string[]]$Extra = @())
$godot = "D:\Projects\Chibi-Agent-Project\Deployments\Raphael\godot\Godot_v4.7.2-stable_win64_console.exe"
if (-not (Test-Path $godot)) { $godot = "D:\Projects\Chibi-Agent-Project\Deployments\Raphael\godot\Godot_v4.7.2-stable_win64.exe" }
$log = Join-Path $env:TEMP "godot-cpu-bench.log"
$args_ = @("--path", "`"$Project`"", "--resolution", "520x1000", "--", "--model=$Model", "--clip=$Clip",
           "--height=520", "--offscreen", "--seconds=$Seconds") + $Extra
$p = Start-Process $godot -ArgumentList $args_ -PassThru -RedirectStandardOutput $log -WindowStyle Hidden
Start-Sleep 10   # model load + Mixamo bake
$p.Refresh(); $c0 = $p.TotalProcessorTime.TotalMilliseconds; $t0 = Get-Date
Start-Sleep ([math]::Max(5, $Seconds - 14))
$p.Refresh(); $ms = ($p.TotalProcessorTime.TotalMilliseconds - $c0) / ((Get-Date) - $t0).TotalSeconds
$p.WaitForExit(60000) | Out-Null
$fps = ((Select-String -Path $log -Pattern "RAPHAEL3D (fps|cost|coat pen)") | ForEach-Object { $_.Line -replace "RAPHAEL3D ", "" }) -join " | "
"{0,-30} CPU {1,6:N1} ms/s   {2}" -f ($Extra -join " "), $ms, $fps
