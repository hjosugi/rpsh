# rpsh-conformance: level=c2
# Wait-Process waits for processes this case starts. Nothing here signals one.
function show($e) {
    "$($e.FullyQualifiedErrorId) | $($e.CategoryInfo) | $($e.Exception.Message) | $($e.TargetObject)" -replace '\d+', 'N'
}
function child($seconds) { Start-Process sleep -ArgumentList $seconds -PassThru }

$a = child 0.2; Wait-Process -Id $a.Id; $a.HasExited
$a = child 0.2; $r = Wait-Process $a.Id; "[$r]"; $a.HasExited
$a = child 0.2; $a | Wait-Process; $a.HasExited
$a = child 0.2; Wait-Process -InputObject $a; $a.HasExited
$a = child 0.2; $r = Wait-Process -Id $a.Id -PassThru; "$($r.Id -eq $a.Id) $($r.HasExited)"

Wait-Process -Id 2147483647 -ErrorAction SilentlyContinue
show $Error[0]

$a = child 3
Wait-Process -Id $a.Id -Timeout 0 -ErrorAction SilentlyContinue
show $Error[0]
$a.HasExited
try { Wait-Process -Id $a.Id -TimeoutSec 0 -ErrorAction Stop } catch { $_.FullyQualifiedErrorId }
$b = child 0.2
Wait-Process -Id $a.Id, $b.Id -Any
"$($a.HasExited) $($b.HasExited)"
Wait-Process -Id $a.Id
"$($a.HasExited) $($a.ExitCode)"
