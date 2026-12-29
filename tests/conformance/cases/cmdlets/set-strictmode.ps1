# rpsh-conformance: level=c1
# Set-StrictMode parameters, versions and scoping.
function t($block) {
    try { & $block } catch { $_.FullyQualifiedErrorId; "$_" }
}
function g($name) { try { $nope; "$name lax" } catch { "$name $($_.FullyQualifiedErrorId)" } }

'== binding'
t { Set-StrictMode }
t { Set-StrictMode -Version 0 }
t { Set-StrictMode -Version 2.5 }
t { Set-StrictMode -Version 5.2 }
t { Set-StrictMode -Version 8 }
t { Set-StrictMode -Version abc }
t { Set-StrictMode -Version $null }
t { Set-StrictMode -Nope }
t { Set-StrictMode 2 }
t { Set-StrictMode -Off -Version 2 }
t { Set-StrictMode -Version }
foreach ($v in '1', '1.0', '2', '3', '4.0', '5.0', '5.1', '6.2', '7.0', '7.7', '3.0.0.1', 'latest') {
    t { Set-StrictMode -Version $v; "ok $v" }
}
$null -eq (Set-StrictMode -Version 3)
Set-StrictMode -Off

'== scope'
function on { Set-StrictMode -Version 2 }
on; g function
& { Set-StrictMode -Version 2 }; g call-operator
. { Set-StrictMode -Version 2 }; g dot-source
Set-StrictMode -Off
1 | ForEach-Object { Set-StrictMode -Version 2 }; g foreach-object
Set-StrictMode -Off
& {
    Set-StrictMode -Version 2
    g child
    & { Set-StrictMode -Off; g child-off }
    g after-child-off
}
& {
    Set-StrictMode -Version 2
    Set-StrictMode -Off:$false
    g off-false
}
Set-StrictMode -Version 2
$closure = { try { $nope; 'closure lax' } catch { 'closure strict' } }.GetNewClosure()
& $closure
$block = { try { $nope; 'block lax' } catch { 'block strict' } }
& $block
$block.Invoke()
