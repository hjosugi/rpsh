# rpsh-conformance: level=c2
# -WhatIf and $WhatIfPreference stop Set-, New-, Clear- and Remove-Variable.
$a = 1
Set-Variable a 2 -WhatIf
Set-Variable -Name b -Value 'x y' -WhatIf
"[$b]"
New-Variable c 5 -WhatIf
"[$c]"
$p = Set-Variable a 9 -PassThru -WhatIf
"[$p] $a"
$x1 = 1; $x2 = 2
Remove-Variable x* -WhatIf
Clear-Variable x1, x2 -WhatIf
"$x1$x2"
Set-Variable a 3 -WhatIf:$false; $a
$WhatIfPreference = $true
Set-Variable a 4
Remove-Variable a
"$a"
$WhatIfPreference = $false
