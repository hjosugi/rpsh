# rpsh-conformance: level=c1
# Get-, Set-, New-, Clear- and Remove-Variable.
$x = 5
(Get-Variable x).Value
Get-Variable -Name x -ValueOnly
Set-Variable -Name y -Value 3
$y
New-Variable z 4
$z
Clear-Variable z
"[$z]"
Remove-Variable y
"[$y]"
