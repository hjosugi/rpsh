# rpsh-conformance: level=c1
# The simplified form of Where-Object takes every comparison operator.
$rows = [pscustomobject]@{ n = 'Alpha'; size = 3; tags = 'a', 'b'; on = $true },
    [pscustomobject]@{ n = 'beta'; size = 10; tags = 'c'; on = $false }
function show($kept) { "[$(($kept | ForEach-Object { $_.n }) -join ',')]" }
show ($rows | Where-Object n -match '^a')
show ($rows | Where-Object n -cmatch '^a')
show ($rows | ? n -notmatch 'ph')
show ($rows | ? n -ceq 'alpha')
show ($rows | ? n -in 'beta', 'gamma')
show ($rows | ? n -notin 'beta', 'gamma')
show ($rows | ? tags -contains 'b')
show ($rows | ? tags -notcontains 'b')
show ($rows | ? size -is [int])
show ($rows | ? size -isnot [string])
show ($rows | ? size -gt 5)
show ($rows | ? size -ieq 3)
show ($rows | ? -Property size -Value 10 -EQ)
show ($rows | ? on)
show ($rows | ? -Not on)
show ($rows | ? on -Not)
show ($rows | ? tags -eq 'c')
