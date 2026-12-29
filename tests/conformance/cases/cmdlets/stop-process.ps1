# rpsh-conformance: level=c2
# Stop-Process on processes that do not run. Nothing here signals one: the paths
# that do are tested inside a PID namespace (rpsh-cli/tests/process_control.rs).
function show($e) {
    "$($e.FullyQualifiedErrorId) | $($e.CategoryInfo) | $($e.Exception.Message) | $($e.TargetObject)"
}

$a = Start-Process true -PassThru -Wait
$Error.Clear()
$a | Stop-Process
Stop-Process -InputObject $a
"errors=$($Error.Count)"
$r = $a | Stop-Process -PassThru
$r.Id -eq $a.Id

# No kernel hands out a process ID this large.
Stop-Process -Id 2147483647 -ErrorAction SilentlyContinue
show $Error[0]
try { Stop-Process 2147483647 -ErrorAction Stop } catch { $_.FullyQualifiedErrorId }
(Get-Alias spps).Definition
