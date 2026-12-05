# rpsh-conformance: level=c2
# Tee-Object destinations, -LiteralPath, -InputObject, and encoding.
foreach ($name in 'teed-literal.txt', 'teed-object.txt', 'teed-ascii.txt') {
    if (Test-Path $name) { Remove-Item $name }
}
'a', 'b' | Tee-Object -LiteralPath teed-literal.txt | ForEach-Object { "lit:$_" }
Get-Content teed-literal.txt
Remove-Item teed-literal.txt
Tee-Object -InputObject 5 -Variable single | Out-Null
"single=$single type=$($single.GetType().Name)"
1, 2 | Tee-Object -Variable many | Out-Null
"many=$($many.Count):$($many -join ',')"
'hello' | Tee-Object -FilePath teed-ascii.txt -Encoding ascii | Out-Null
Get-Content teed-ascii.txt
Remove-Item teed-ascii.txt
[pscustomobject]@{ Name = 'a'; Value = 1 }, [pscustomobject]@{ Name = 'b'; Value = 2 } |
    Tee-Object -FilePath teed-object.txt |
    ForEach-Object { "pipe:$($_.Name)" }
Get-Content teed-object.txt
Remove-Item teed-object.txt
