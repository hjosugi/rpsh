# rpsh-conformance: level=c1
# Add-History, Get-History and Clear-History. A script's history holds only
# what Add-History put there.
function new($line, $status = 'Completed') {
    [pscustomobject]@{ CommandLine = $line; ExecutionStatus = $status; StartExecutionTime = '2020-01-02 03:04:05'; EndExecutionTime = '2020-01-02 03:04:05.5' }
}
function ids { "[$((Get-History | ForEach-Object { "$($_.Id):$($_.CommandLine)" }) -join ',')]" }
function errors($found) { foreach ($e in $found) { "$($e.FullyQualifiedErrorId) | $($e.CategoryInfo) | $($e.Exception.Message)" } }
function t($block) { try { & $block } catch { "! $($_.FullyQualifiedErrorId) | $($_.Exception.Message)" } }

'== empty'
@(Get-History).Count
$MaximumHistoryCount

'== add'
foreach ($bad in 'abc', 5, ([pscustomobject]@{ CommandLine = 'x' }), (new x 'nope'), (new x $null)) {
    Add-History -InputObject $bad -ErrorAction SilentlyContinue -ErrorVariable found
    errors $found
}
Add-History (new a), (new b 4), (new c 'failed')
new d | Add-History -Passthru | ForEach-Object { "$($_.Id) $($_.CommandLine) $($_.ExecutionStatus) $($_.GetType().FullName)" }
Get-History | ForEach-Object { "$($_.Id) $_ $($_.ExecutionStatus) $($_.Duration.TotalMilliseconds) $($_.StartExecutionTime.Year) $($_.Duration)" }
Get-History -Id 1 | Add-History -Passthru | ForEach-Object Id
ids

'== get'
(Get-History -Id 3, 1).Id
(Get-History 2).Id
(2 | Get-History).Id
(Get-History -Count 2).Id
(Get-History -Id 3 -Count 2).Id
(Get-History -Id 2 -Count 9).Id
@(Get-History -Count 0).Count
@(Get-History -Id 99 -Count 2).Count
@(Get-History -Count 99).Count
(Get-History -Id 3, 99, 1 -ErrorAction SilentlyContinue -ErrorVariable found).Id
errors $found
t { Get-History -Id 0 }
t { Get-History -Count -1 }
t { Get-History -Id 1, 2 -Count 2 }
t { Get-History -Nope }

'== clear'
function reset {
    Clear-History
    Add-History (new a), (new b), (new a), (new ab), (new a), (new abc), (new z)
}
function clear($name, $block) {
    reset
    $base = (Get-History)[0].Id
    t $block
    "$name $((Get-History | ForEach-Object { "$($_.Id - $base):$($_.CommandLine)" }) -join ',')"
}
clear all { Clear-History }
clear literal { Clear-History -CommandLine a }
clear literal-newest { Clear-History -CommandLine a -Newest }
clear literal-two { Clear-History -CommandLine a, b }
clear literal-count { Clear-History -CommandLine a -Count 2 }
clear literal-count-newest { Clear-History -CommandLine a -Count 2 -Newest }
clear wildcard { Clear-History -CommandLine 'a*' }
clear wildcard-count { Clear-History -CommandLine 'a*' -Count 2 -Newest }
clear question { Clear-History -CommandLine 'a?' }
clear bracket { Clear-History -CommandLine '[az]' }
clear case { Clear-History -CommandLine 'ABC' }
clear id { Clear-History (Get-History)[3].Id, (Get-History)[1].Id }
clear id-count { Clear-History -Id (Get-History)[3].Id -Count 2 }
clear id-count-newest { Clear-History -Id (Get-History)[3].Id -Count 2 -Newest }
clear id-newest { Clear-History -Id (Get-History)[3].Id -Newest }
clear count { Clear-History -Count 2 }
clear count-newest { Clear-History -Count 2 -Newest }
clear newest { Clear-History -Newest }
clear bad-count { Clear-History -Count 0 }
clear bad-id { Clear-History -Id 0 }
clear ids-count { Clear-History -Id 1, 2 -Count 2 }
clear lines-count { Clear-History -CommandLine a, b -Count 2 }
clear both { Clear-History -Id 1 -CommandLine a }
clear missing { Clear-History -Id 9999 -ErrorAction SilentlyContinue -ErrorVariable found; errors $found }

'== capacity'
Clear-History
$MaximumHistoryCount = 2
Add-History (new m1), (new m2), (new m3)
(Get-History).CommandLine
$MaximumHistoryCount = 4096
@(Get-History).Count
