# rpsh-conformance: level=c1
# Set-PSDebug -Strict and -Off set and clear strict mode 1 of the global scope.
function t($block) {
    try { & $block } catch { "! $($_.FullyQualifiedErrorId) | $($_.CategoryInfo) | $($_.Exception.Message)" }
}
function g($name) { try { $nope; "$name lax" } catch { "$name $($_.FullyQualifiedErrorId)" } }

'== binding'
t { Set-PSDebug }
t { Set-PSDebug -Trace 3 }
t { Set-PSDebug -Trace -1 }
t { Set-PSDebug -Off -Strict }
t { Set-PSDebug -Nope }

'== strict'
$null -eq (Set-PSDebug -Strict)
g on
"in-string=$nope"
'ab'.Length
& { Set-StrictMode -Off; g child-off }
Set-PSDebug -Off
g off
function f { Set-PSDebug -Strict }
f
g from-function
Set-PSDebug -Strict:$false
g strict-false
Set-StrictMode -Version 2
Set-PSDebug -Off
g cleared-strict-mode
Set-PSDebug -Strict
Set-StrictMode -Off
g then-strict-mode-off
Set-PSDebug -Strict -Trace 0
g with-trace-0
Set-PSDebug -Trace 0
g trace-0-keeps-it
