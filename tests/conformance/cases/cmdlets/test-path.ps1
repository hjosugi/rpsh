# rpsh-conformance: level=c2
# Test-Path checks whether a path exists, with type and time filters.
$tmp = [io.path]::GetTempFileName()
$dir = [io.path]::GetTempPath()
"exists file: " + (Test-Path $tmp)
"exists dir: " + (Test-Path $dir -PathType Container)
"exists leaf: " + (Test-Path $tmp -PathType Leaf)
"missing: " + (Test-Path "$tmp-nope")
"missing container: " + (Test-Path "$dir-nope" -PathType Container)
"missing leaf: " + (Test-Path "$tmp-nope" -PathType Leaf)
"isvalid ok: " + (Test-Path "/tmp/ok" -IsValid)
"isvalid bad: " + (Test-Path "/tmp/|bad" -IsValid)
"newer-than past: " + (Test-Path $tmp -NewerThan (Get-Date -Year 2020 -Month 1 -Day 1))
"older-than future: " + (Test-Path $tmp -OlderThan (Get-Date -Year 2030 -Month 1 -Day 1))
Remove-Item $tmp
