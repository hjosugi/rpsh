# rpsh-conformance: level=c1
# The HistoryInfo table view.
$PSStyle.OutputRendering = 'PlainText'
function new($line, $end) {
    [pscustomobject]@{ CommandLine = $line; ExecutionStatus = 'Completed'; StartExecutionTime = '2020-01-02 00:00:00'; EndExecutionTime = $end }
}
Add-History (new 'Get-Thing -Name abc' '2020-01-02 01:02:03.4567'), (new ('x' * 100) '2020-01-02 00:00:00'), (new "a`nb" '2020-01-03 00:00:00')
Add-History (new 'minutes' '2020-01-02 00:12:00.25'), (new 'seconds' '2020-01-02 00:00:07')
Get-History
'between'
Get-History -Id 1, 4 | Format-Table -AutoSize
