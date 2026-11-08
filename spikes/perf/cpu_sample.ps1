# CPU per Raphael process over a window: ms of CPU per second (1000 = one full core).
#   powershell -File spikes\perf\cpu_sample.ps1 [-Seconds 30]
param([int]$Seconds = 30)
$names = @{}
Get-CimInstance Win32_Process -Filter "Name like 'python%' or Name like 'Godot%' or Name like 'ollama%' or Name='llama-server.exe'" |
    ForEach-Object { $names[[int]$_.ProcessId] = ([regex]::Match("$($_.CommandLine)", 'chibi_\w+|Godot|llama-server|ollama.*serve')).Value }
$ids = $names.Keys | Where-Object { $names[$_] }
$a = @{}; Get-Process -Id $ids -ErrorAction SilentlyContinue | ForEach-Object { $a[$_.Id] = $_.TotalProcessorTime.TotalMilliseconds }
Start-Sleep -Seconds $Seconds
Get-Process -Id $ids -ErrorAction SilentlyContinue | ForEach-Object {
    [pscustomobject]@{ Proc = $names[$_.Id]; CPU_ms_per_s = [math]::Round(($_.TotalProcessorTime.TotalMilliseconds - $a[$_.Id]) / $Seconds, 1) }
} | Where-Object CPU_ms_per_s -gt 0.5 | Sort-Object CPU_ms_per_s -Descending | Format-Table -Auto
