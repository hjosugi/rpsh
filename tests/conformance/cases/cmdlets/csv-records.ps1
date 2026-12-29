# rpsh-conformance: level=c1
# CSV records: quoting, spaces, comment lines, missing cells and nulls.
'--1'; "a,b`n1,2`n3,4" | ConvertFrom-Csv | % { "$($_.a)|$($_.b)" }
'--2'; '#TYPE My.T', 'a', '1' | ConvertFrom-Csv | % { "$($_.a)" }
'--3'; ConvertTo-Csv -InputObject ([pscustomobject]@{a=1})
'--4'; (ConvertFrom-Csv -InputObject "a`n1").a
'--5'; 'abc', 'de' | ConvertTo-Csv
'--6'; [pscustomobject]@{a=$null;b='';c=@(1,2);d=$true;e=1.5} | ConvertTo-Csv
'--7'; [pscustomobject]@{a=1}, [pscustomobject]@{b=2}, [pscustomobject]@{a=3;b=4} | ConvertTo-Csv
'--8'; "a,b`r`n`"x`r`ny`",2`r`n" | ConvertFrom-Csv | % { "[$($_.a)][$($_.b)]" }
'--9'; 'a', '1', '', '2' | ConvertFrom-Csv | % { "[$($_.a)]" }
'--10'; "a`n1", "2" | ConvertFrom-Csv | % { "[$($_.a)]" }
'--11'; 1, 2 | ConvertTo-Csv
'--1'; [pscustomobject]@{a=1;b=2}, [pscustomobject]@{a=3}, [pscustomobject]@{b=4;a=5}, [pscustomobject]@{c=6} | ConvertTo-Csv
'--2'; 'a, "b c" ,d', '1, "x,y" ,  3', 'p"q,"r"s,t' | ConvertFrom-Csv | ConvertTo-Json -Compress
'--3'; 'a,b,c', '1', '1,,', '1,"",3,4' | ConvertFrom-Csv | ConvertTo-Json -Compress
'--4'; [pscustomobject]@{n=-1.5e300;h=@{k=1}} | ConvertTo-Csv
'--5'; @{k=1} | ConvertTo-Csv
'--6'; $true, 5, 2.5 | ConvertTo-Csv; 'n:' + @($true, 5 | ConvertTo-Csv).Count
'--7'; ([pscustomobject]@{a=1} | ConvertTo-Csv -NoTypeInformation)
'--9'; 'a;b', '1;2' | ConvertFrom-Csv -Delimiter ';' | ConvertTo-Csv -Delimiter ';'
'--11'; 'a', '#1', '#TYPE x' | ConvertFrom-Csv | ConvertTo-Json -Compress
'a ,b ,c', "1 , `"2`" x ,`t3`t" | ConvertFrom-Csv | ConvertTo-Json -Compress
'a,b', '"1","2"', '"",x', ',', ' ' | ConvertFrom-Csv | ConvertTo-Json -Compress
'a,b', '"1', '2",3' | ConvertFrom-Csv | ConvertTo-Json -Compress
"a`rb" | ConvertFrom-Csv | ConvertTo-Json -Compress
'--'; $null = 'a,b,' , '1,2,3' | ConvertFrom-Csv
'a,,c', '1,2,3' | ConvertFrom-Csv | ConvertTo-Json -Compress
[pscustomobject]@{a='x,y';b="l1`nl2";c=' s '} | ConvertTo-Csv -UseQuotes AsNeeded
'--12'; 'a,b', '1,', ',2', '3,,' | ConvertFrom-Csv | ConvertTo-Json -Compress
'--13'; "a,b`n1,`n,2`n" | ConvertFrom-Csv | ConvertTo-Json -Compress
'a,b,c', '1,', '2,,' | ConvertFrom-Csv | ConvertTo-Json -Compress
"a,b,c`n1,`n2,,`n" | ConvertFrom-Csv | ConvertTo-Json -Compress
"a,b,c`n1,`n2,," | ConvertFrom-Csv | ConvertTo-Json -Compress
"a,b,c`r`n1,`r`n2,,`r`n" | ConvertFrom-Csv | ConvertTo-Json -Compress
'--'; 'a', '#1', 'x' | ConvertFrom-Csv | ConvertTo-Json -Compress
'--'; 'a', '2', '#1', 'x' | ConvertFrom-Csv | ConvertTo-Json -Compress
'--'; '#c', 'a', '1' | ConvertFrom-Csv | ConvertTo-Json -Compress
'--'; 'a', '"#1"', ' #2', '#TYPE y' | ConvertFrom-Csv | ConvertTo-Json -Compress
'--'; "a`n#1`n2" | ConvertFrom-Csv | ConvertTo-Json -Compress
$f = (New-TemporaryFile).FullName
Set-Content -Path $f -NoNewline -Value "#TYPE T`n#c`na,b`n#1,2`n3,`n4,"
Import-Csv $f | ConvertTo-Json -Compress
Remove-Item $f
