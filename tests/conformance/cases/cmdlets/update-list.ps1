# rpsh-conformance: level=c2
# Update-List list modifiers and mutable list properties.
$modifier = Update-List -Add 4, 5 -Remove 2
"modifier=$($modifier.Add -join ',')|$($modifier.Remove -join ',')"
$replace = Update-List -Replace 9, 9
"replace=$($replace.Replace -join ',')"
$item = [pscustomobject]@{ Name = 'a'; Tags = [System.Collections.ArrayList]@('x', 'y') }
$out = Update-List -InputObject $item -Property Tags -Add 'z'
"add=$($item.Tags -join ',')|$($out.Name)"
Update-List -InputObject $item -Property Tags -Remove 'X' | Out-Null
"remove=$($item.Tags -join ',')"
Update-List -InputObject $item -Property Tags -Replace @('a', 'a') | Out-Null
"replaceprop=$($item.Tags -join ',')"
