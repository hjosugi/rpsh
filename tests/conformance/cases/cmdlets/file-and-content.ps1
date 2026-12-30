# rpsh-conformance: level=c2
# Exercise provider paths with literal square brackets and multiple files.
$d = New-TemporaryDirectory
try {
    $a = Join-Path $d.FullName 'a[1].txt'
    $b = Join-Path $d.FullName 'b.txt'
    Set-Content -LiteralPath $a -Value 'one','two'
    Set-Content -LiteralPath $b -Value 'three'
    Get-ChildItem -LiteralPath $d.FullName -Name | Sort-Object
    Get-Content -LiteralPath $a,$b -TotalCount 1
    Add-Content -LiteralPath $b -Value 'four'
    Get-Content -LiteralPath $b -Tail 1
} finally {
    Remove-Item -LiteralPath $d.FullName -Force -Recurse
}
