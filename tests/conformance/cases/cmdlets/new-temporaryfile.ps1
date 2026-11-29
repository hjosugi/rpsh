# rpsh-conformance: level=c2
# New-TemporaryFile creates a uniquely named file in the temporary directory.
$f = New-TemporaryFile
$f.GetType().FullName
$f.Name.StartsWith('tmp')
$f.Name.EndsWith('.tmp')
$f.Name.Length
Test-Path $f.FullName
Remove-Item $f.FullName
Test-Path $f.FullName
