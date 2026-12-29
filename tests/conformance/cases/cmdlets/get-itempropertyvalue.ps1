# rpsh-conformance: level=c1
# Get-ItemPropertyValue writes bare property values of file system items.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
Set-Content a.txt 'abc'
Set-Content b.txt 'de'
Get-ItemPropertyValue a.txt Length
Get-ItemPropertyValue -Path a.txt, b.txt -Name Length, Name
Get-ItemPropertyValue *.txt length
(Get-ItemPropertyValue a.txt IsReadOnly).GetType().Name
Get-ItemPropertyValue -LiteralPath a.txt -Name Extension
gpv a.txt BaseName
try { Get-ItemPropertyValue a.txt Nope, Length } catch { $_.FullyQualifiedErrorId; "$_" }
Get-ItemPropertyValue rpsh-missing.txt Length -ErrorAction SilentlyContinue
$Error[0].FullyQualifiedErrorId
Set-Location ..
Remove-Item $dir.FullName -Recurse
