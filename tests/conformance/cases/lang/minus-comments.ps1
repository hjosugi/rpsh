# rpsh-conformance: level=c1
# `-` next to a value subtracts, and block comments are skipped.
$a = 5; $a-1; 2-1; (5)-1; $a.ToString().Length-1
$x = 9; $x-=1; $x; $x -=2; $x; 10-2-3
Write-Output a-1 -1
$a = 3; $i = $a--; "$i $a"; $a - -1; $a -1; $a - 1
$c = 1, 2, 3; $c.Count-1; $c[$c.Count-1]; $c[-1]; $c[0]-1; [int]-1; $y = [int]-2; $y; $c[1] -1
(1, -1) -join ','
function f { return -1 }; f
@{ b = -1 }.b-1
"$($a-1)"
$true -and -1 -eq -1
if ($a -gt -1) { 'gt' }
"str"-replace 's', 'S'
[math]::Abs(-3)-1
<#
.SYNOPSIS
  A header comment, as most scripts have.
#>
function g { <# inline #> param($n) "n=$n" }
g 1 <# trailing #>
2 <#
#> + 3
