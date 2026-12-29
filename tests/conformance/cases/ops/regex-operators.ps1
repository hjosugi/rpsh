# rpsh-conformance: level=c1
# Regex operators fold case, keep .NET quantifier, anchor and replacement rules.
'ABC' -match 'b'
$Matches[0]
'abc' -cmatch 'B'
'_x' -match '[A-z]'
$Matches[0]
'10' -match '^\d{1,3}$'
'aaaa' -match 'a{2,3}'
$Matches[0]
'<a><b>' -match '<.*?>'
$Matches[0]
"a`tb" -match 'a\tb'
'foo bar' -match '\bbar\b'
'foobar' -match '\Bbar'
'a-b' -match '[\w-]+'
$Matches[0]
'a]b' -match '[]]'
'aa' -match '(a)\1'
'AB' -match '(?i)ab'
'ab' -match 'a(?=b)'
'ab' -match '(?<=a)b'
'abc' -match '\x62\z'
"a`n" -match 'a$'
'ab' -match '(?<first>a)b'
$Matches['first']
'１２３' -match '^\d+$'
'b' -match '(a?)*'
$Matches.Count
'ab' -match '(x)?b'
$Matches.Count
'2026-12-29' -match '(?<y>\d{4})-(?<m>\d\d)-(\d\d)'
$Matches.Count
$Matches['y']
$Matches[1]
'abc' -match '(a)(b)'
$Matches.GetType().FullName
$Matches
'--replace'
'aaa' -replace '^a', 'x'
'abc' -replace '$', '!'
'abc' -replace 'x*', '-'
'a1b22' -replace '\d*', '-'
'aaa' -replace 'a*', '-'
'abc' -replace 'b', '[$&]'
'abc' -replace '(b)', '${1}0'
'abc' -replace 'b', '$0$2'
'abc' -replace 'b', '$`|$'''
'abc' -replace 'b'
'Hello World' -replace 'o (w)', 'O $1'
'abc' -creplace 'B', 'z'
'abc' -replace 'b', { $_.Value.ToUpper() }
'a1b22' -replace '\d+', { "<$($_.Value)@$($_.Index)>" }
@('ab', 'cd') -replace 'b|c', '_'
'--split'
('abc' -split '') -join '|'
('abc' -split '', 2) -join '|'
('aaa' -split '^a') -join '|'
('a1b2c' -split '(\d)') -join '|'
('a,b,c' -split ',', 2) -join '|'
('a,b,c' -split ',', -1) -join '|'
('a.b' -split '.', 0, 'SimpleMatch') -join '|'
('aXbxc' -split 'x') -join '|'
('aXbxc' -csplit 'x') -join '|'
(@('a,b', 'c') -split ',') -join '|'
('' -split ',').Count
'--collections'
@('ab', 'cd') -match 'a'
@('ab', 'cd') -notmatch 'a'
'--select-string and switch'
('Hello', 'bye' | Select-String 'hello').Line
('a1', 'b2' | Select-String '[A-Z]\d').Count
switch -regex ('ABC') { '^a' { 'hit' } default { 'miss' } }
