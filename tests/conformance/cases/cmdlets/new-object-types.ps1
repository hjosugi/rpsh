# rpsh-conformance: level=c2
# New-Object constructors for the collection and version types scripts use.
$a = New-Object System.Collections.ArrayList
$a.Add(1) | Out-Null; $a.Add(2) | Out-Null
"$($a.GetType().FullName)|$($a.Count)|$($a -join ',')"
$h = New-Object System.Collections.Hashtable
$h['x'] = 1
"$($h.GetType().FullName)|$($h.Count)|$($h['x'])"
$l = New-Object "System.Collections.Generic.List[object]"
$l.Add('a') | Out-Null; $l.Add('b') | Out-Null
"$($l.GetType().FullName)|$($l.Count)|$($l -join ',')"
$v = New-Object System.Version -ArgumentList 1,2,3
"$($v.ToString())|$($v.Major)|$($v.Minor)"
(New-Object System.Version).ToString()
(New-Object System.Version -ArgumentList '1.2.3').ToString()
$o = New-Object System.Object
"$($o.GetType().FullName)|$($o.PSObject.Properties.Name -join ',')"
