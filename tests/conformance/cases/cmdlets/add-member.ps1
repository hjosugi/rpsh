# rpsh-conformance: level=c2
# Add-Member note properties, force, type names, and pipeline output.
[pscustomobject]@{ A = 1 } | Add-Member -NotePropertyName B -NotePropertyValue 2 -PassThru | ForEach-Object { "$($_.A)|$($_.B)" }
$o = [pscustomobject]@{ A = 1 }
Add-Member -InputObject $o -NotePropertyName B -NotePropertyValue 2
"$($o.A)|$($o.B)"
Add-Member -InputObject $o -NotePropertyMembers @{ C = 3; D = 'x' }
"$($o.C)|$($o.D)"
Add-Member -InputObject $o -NotePropertyName A -NotePropertyValue 9 -Force
$o.A
Add-Member -InputObject $o -NotePropertyName E -NotePropertyValue 5 -TypeName Custom.Type
"$($o.E)|$($o.PSTypeNames[0])"
$p = [pscustomobject]@{ A = 1 }
Add-Member -InputObject $p -MemberType NoteProperty -Name X -Value 7
$p.X
$q = [pscustomobject]@{ A = 1 }
($q | Add-Member -NotePropertyName B -NotePropertyValue 2 | Measure-Object).Count
$r = [pscustomobject]@{}
Add-Member -InputObject $r -NotePropertyMembers ([ordered]@{ Z = 1; A = 2 })
$r.psobject.Properties.Name -join ','
([pscustomobject]@{ A = 1 } | Add-Member -NotePropertyName B -NotePropertyValue 2 -PassThru | Get-Member -Name B).Name
