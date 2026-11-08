# Chat model: cold load time, first-token time, and the runner's RAM / VRAM while loaded.
#   powershell -File spikes\perf\bench_chat_load.ps1 [-Model qwen3.5:4b] [-NumCtx 8192] [-Options '{"num_gpu":99}']
param([string]$Model = "qwen3.5:4b", [int]$NumCtx = 8192, [string]$Options = "", [string]$Url = "http://127.0.0.1:11434")
$opts = @{ num_ctx = $NumCtx; temperature = 0.4 }
if ($Options) { ($Options | ConvertFrom-Json).PSObject.Properties | ForEach-Object { $opts[$_.Name] = $_.Value } }
Invoke-RestMethod "$Url/api/generate" -Method Post -Body (@{ model = $Model; keep_alive = 0 } | ConvertTo-Json) -ContentType "application/json" | Out-Null
Start-Sleep 2
$body = @{ model = $Model; stream = $false; think = $false; keep_alive = "90s"; options = $opts
           messages = @(@{ role = "user"; content = "Say hello in five words." }) } | ConvertTo-Json -Depth 5
$t = [Diagnostics.Stopwatch]::StartNew()
$r = Invoke-RestMethod "$Url/api/chat" -Method Post -Body $body -ContentType "application/json"
$total = $t.Elapsed.TotalSeconds
$p = Get-CimInstance Win32_Process -Filter "Name='llama-server.exe'" | Sort-Object PrivatePageCount -Descending | Select-Object -First 1
$c = Get-Counter "\GPU Process Memory(pid_$($p.ProcessId)_*)\Dedicated Usage", "\GPU Process Memory(pid_$($p.ProcessId)_*)\Shared Usage" -ErrorAction SilentlyContinue
$ded = ($c.CounterSamples | Where-Object Path -match "dedicated" | Measure-Object CookedValue -Sum).Sum / 1MB
$sh = ($c.CounterSamples | Where-Object Path -match "shared" | Measure-Object CookedValue -Sum).Sum / 1MB
"{0} ctx {1} {2}: load {3:N1} s, eval {4:N2} s ({5} tok), request {6:N1} s | runner private {7:N0} MB, ws {8:N0} MB, VRAM {9:N0} MB, shared GPU {10:N0} MB" -f $Model, $NumCtx, $Options,
    ($r.load_duration / 1e9), ($r.eval_duration / 1e9), $r.eval_count, $total, ($p.PrivatePageCount / 1MB), ($p.WorkingSetSize / 1MB), $ded, $sh
