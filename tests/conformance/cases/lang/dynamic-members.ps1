# rpsh-conformance: level=c1
# Member names given at run time, unary -split, missing members and block operands.
$a='A'; Write-Output $a.txt
$null -eq 'x'.NoSuchMember
(5).Missing -eq $null
{1} -is [scriptblock]
$o=@{a=1;'a b'=2}; $p='a'; $o.$p; $o.'a b'; $o."$p"; $o.($p)
$o=[pscustomobject]@{a=3}; $o.'a'; $o.$p
$s='abc'; $m='ToUpper'; $s.$m()
$n='Max'; [math]::$n(1,2)
$x = -split ' a  b c '; $x.Count; $x -join '|'
