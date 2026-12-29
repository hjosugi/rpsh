# rpsh-conformance: level=c1
# Invoke-History shows the command line and runs it in the caller's scope.
function new($line) {
    [pscustomobject]@{ CommandLine = $line; ExecutionStatus = 'Completed'; StartExecutionTime = '2020-01-02'; EndExecutionTime = '2020-01-02' }
}
function t($block) {
    try { & $block } catch { "! $($_.FullyQualifiedErrorId) | $($_.CategoryInfo) | $($_.Exception.Message)" }
}
t { Invoke-History }
Add-History (new '"one"'), (new '"two $(1 + 1)"'), (new '40 + 2')
t { Invoke-History }
t { $r = Invoke-History; "r=$r" }
t { Invoke-History 1 }
t { Invoke-History -Id ' 2 ' }
t { Invoke-History '"tw' }
t { Invoke-History -Id $null }
t { [pscustomobject]@{ Id = 1 } | Invoke-History }
t { Get-History -Id 2 | Invoke-History }
t { Invoke-History 'zzz' }
t { Invoke-History 9 }
t { Invoke-History -1 }
t { Invoke-History '' }
t { Get-History | Invoke-History }
Add-History (new '$set = 7'), (new "1`n2"), (new 'throw "boom"')
Invoke-History 4
"set=$set"
Invoke-History 5
t { Invoke-History }
