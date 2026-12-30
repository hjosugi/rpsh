# rpsh-conformance: level=c2
# UTF-16, comparison filtering, captures, replacements and conversion.
$s = 'A😀あ'
$s.Length
$s.Substring(1,2)
[int]$s[3]
([int]::MaxValue + 1).GetType().Name
[int]2.5
[int]3.5
2*3+4-1
('ab' * 2) + 'c'
(0,1,2,3 -gt 1) -join '/'
('Ab','ab','bb' -clike 'a?') -join ','
'abc123' -match '^(?<word>[a-z]+)(\d+)$'
$Matches.word
'abc123' -replace '([a-z]+)(\d+)', '$2-$1'
(-split ' a   b ') -join ':'
'abba' -like '[a-c]*a'
