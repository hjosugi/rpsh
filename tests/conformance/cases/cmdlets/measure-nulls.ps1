# rpsh-conformance: level=c1
# Null objects are not measured or grouped; a script block is a property.
'1:' + (1,2,3 | Measure-Object { $_ * 10 } -Sum -Maximum).Sum
'2:' + (1,2,3 | Measure-Object -Property { $_ * 10 } -Maximum).Maximum
'3:' + (1,2,3 | Measure-Object { $_ * 10 } -Sum).Property
'4:' + ($null,1,$null | Measure-Object).Count
'5:' + ($null | Measure-Object).Count
'6:' + (@($null,1) | Measure-Object -Sum).Count
'7:' + ([pscustomobject]@{a=$null},[pscustomobject]@{a=2} | Measure-Object a -Sum).Count
'8:' + (Measure-Object -InputObject $null).Count
'9:' + ('' | Measure-Object).Count
'--g'
$null,1,$null | Group-Object | ForEach-Object { "[$($_.Name)]$($_.Count)" }
'--g2'
[pscustomobject]@{a=$null},[pscustomobject]@{a=2},[pscustomobject]@{b=1} | Group-Object a | ForEach-Object { "[$($_.Name)]$($_.Count)" }
'--so'
@($null,2,$null,1 | Sort-Object).Count
'--no'
"$(New-Object Version 1,2)"
"$(New-Object -TypeName Version 3,4,5)"
