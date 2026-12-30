# rpsh-conformance: level=c2
# Preserve delimiters, quotes and case through several cmdlets.
$items = [pscustomobject]@{Name='a,b';Note='x"y'},[pscustomobject]@{Name='B';Note=''}
$rows = $items | ConvertTo-Csv -NoTypeInformation
$rows
$back = $rows | ConvertFrom-Csv
$back | ForEach-Object { "$($_.Name)|$($_.Note)" }
$rows | Select-String -Pattern 'a,b' | ForEach-Object { "$($_.LineNumber)|$($_.Matches[0].Value)" }
"left=one`nright=two" | ConvertFrom-StringData | ForEach-Object { $_.right }
Get-Date '2026-02-03 00:04:05' -Format 'yyyy-MM-dd HH:mm:ss'
function Emit-Warning { Write-Warning 'notice'; 'ok' }
Emit-Warning 3>&1 | ForEach-Object { $_.ToString() }
function Nested-Messages {
    Write-Warning 'hidden' 3>$null
    Write-Host 'info'
    Write-Verbose 'detail' -Verbose
    Write-Warning 'last'
}
Nested-Messages 3>&1 4>&1 6>&1 | ForEach-Object { "$($_.GetType().Name)|$_" }
Write-Warning 'outside' 3>$null
