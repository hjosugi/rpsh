# rpsh-conformance: level=c2
# New-TemporaryDirectory creates a uniquely named directory.
$d = New-TemporaryDirectory
$d.GetType().FullName
$d.Name.Length
Test-Path $d.FullName
Remove-Item $d.FullName
Test-Path $d.FullName
$p = New-TemporaryDirectory -Prefix pre
$p.Name.StartsWith('pre')
$p.Name.Length
Remove-Item $p.FullName
