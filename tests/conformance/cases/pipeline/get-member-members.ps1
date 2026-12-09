# rpsh-conformance: level=c2
# Get-Member methods, note property definitions, views, and -InputObject.
[pscustomobject]@{ A = 1; B = 'x' } | Get-Member | ForEach-Object { "$($_.Name)|$($_.MemberType)|$($_.Definition)|$($_.TypeName)" }
[pscustomobject]@{ A = 1; B = 'x' } | Get-Member -MemberType NoteProperty | ForEach-Object { "$($_.Name)|$($_.MemberType)" }
[pscustomobject]@{ A = 1 } | Get-Member -MemberType Method | ForEach-Object { "$($_.Name)|$($_.MemberType)" }
[pscustomobject]@{ A = 1 } | Get-Member -MemberType Properties | ForEach-Object { "$($_.Name)|$($_.MemberType)" }
[pscustomobject]@{ A = 1 } | Get-Member -View Extended | ForEach-Object { "$($_.Name)|$($_.MemberType)" }
[pscustomobject]@{ A = 1 } | Get-Member -View Base | ForEach-Object { "$($_.Name)|$($_.MemberType)" }
[pscustomobject]@{ A = 1; B = 2 } | Get-Member -Name 'A*' | ForEach-Object { "$($_.Name)|$($_.MemberType)" }
Get-Member -InputObject ([pscustomobject]@{ A = 1 }) | ForEach-Object { "$($_.Name)|$($_.MemberType)" }
[pscustomobject]@{ I = 1; L = [long]2; D = 1.5; S = 'x'; B = $true; N = $null; A = @(1, 2) } | Get-Member -MemberType NoteProperty | ForEach-Object { "$($_.Name)|$($_.Definition)" }
