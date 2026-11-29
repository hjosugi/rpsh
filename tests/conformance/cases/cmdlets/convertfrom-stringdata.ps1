# rpsh-conformance: level=c2
$h = ConvertFrom-StringData @"
a=1
b=two
"@
$h.GetType().FullName
$h.Count
$h['a']
$h['b']
$h['A']
$h.ContainsKey('B')
$h = ConvertFrom-StringData @"
  a = 1  
# comment
b=2
"@
$h.Count
"[$($h['a'])]"
$h = ConvertFrom-StringData 'a:1`nb:2' -Delimiter ':'
$h['a']
$h['b']
$h = ConvertFrom-StringData "a=1\nb=2"
$h.Count
"[$($h['a'])]"
$a = "x=1`ny=2"
$a | ConvertFrom-StringData | ForEach-Object { $_.Count }
