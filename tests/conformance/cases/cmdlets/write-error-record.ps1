# rpsh-conformance: level=c1
# The record Write-Error builds from each of its parameters.
function show {
    $e = $Error[0]
    "$($e.FullyQualifiedErrorId) | $($e.CategoryInfo) | $($e.Exception.Message) | $($e.TargetObject) | $($e.ToString())"
    "$($e.CategoryInfo.Category) $($e.CategoryInfo.Reason) $($e.CategoryInfo.Activity) [$($e.CategoryInfo.TargetName)] [$($e.CategoryInfo.TargetType)]"
}
Write-Error -Message boom -ErrorAction SilentlyContinue; show
Write-Error boom2 -Category InvalidData -ErrorId E1 -TargetObject tgt -ErrorAction SilentlyContinue; show
Write-Error boom3 -CategoryActivity act -CategoryReason why -CategoryTargetName tn -CategoryTargetType tt -ErrorAction SilentlyContinue; show
'piped' | Write-Error -ErrorAction SilentlyContinue; show
function f { Write-Error inside -ErrorAction SilentlyContinue }
f; show
& { Write-Error block -ErrorAction SilentlyContinue }; show
$Error.Count
Write-Error gone -ErrorAction Ignore
$Error.Count
Write-Error kept -ErrorAction SilentlyContinue -ErrorVariable seen
"$($seen.Count) $seen"
try { Write-Error -Message stopme -ErrorId Q -ErrorAction Stop } catch { $_.FullyQualifiedErrorId; "$_" }
'after'
