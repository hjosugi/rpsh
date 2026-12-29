# rpsh-conformance: level=c1
# Seeded ranges of Get-Random, and Get-Date of piped dates.
"a:$(Get-Random 100 -SetSeed 1) $(Get-Random -Maximum 100 -SetSeed 1)"
"b:$(Get-Random -Minimum 1.5 -Maximum 9.5 -SetSeed 3)"
"c:$(Get-Random -Maximum 2.5 -SetSeed 4)"
"d:$(Get-Random -Minimum 5 -SetSeed 5)"
"e:$(Get-Random (10,20,30) -SetSeed 2)"
"f:$(Get-Random -Minimum -5 -Maximum 5 -SetSeed 6)"
"g:$(Get-Random -Maximum 100 -SetSeed 7 -Count 3)"
'h:' + ([datetime]'2000-03-04' | Get-Date -Format yyyy-MM-dd)
'i:' + ('2001-02-03' | Get-Date -Format yyyy)
'j:' + ([datetime]'2000-03-04' | Get-Date).Year
