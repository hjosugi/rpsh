# rpsh-conformance: level=c1
# $PWD and Get-Location are the same PathInfo.
$PSStyle.OutputRendering = 'PlainText'
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
$root = $PWD.Path
"[$PWD]".Replace($root, 'ROOT')
"$pwd/sub".Replace($root, 'ROOT')
$PWD.ProviderPath -eq $root
$PWD.Path -eq (Get-Location).Path
(Get-Item $PWD).FullName -eq $root
$PWD.GetType().FullName
(Get-Location).GetType().Name
$PWD.Provider.ToString()
Set-Location ..
$PWD.Path -eq $root
Remove-Item -Recurse $dir.FullName
Set-Location /
$PWD
Get-Location
