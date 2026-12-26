# rpsh-conformance: level=c2
2, 1 | oss
1, 2 | oss -Width 3
'a', 'b' | oss -Width 2
oss -InputObject 3
'x' | oss | ForEach-Object { "[$_]" }
(Get-Command oss).CommandType
(Get-Command oss).Name
(Get-Command -CommandType Function -Name oss).CommandType
