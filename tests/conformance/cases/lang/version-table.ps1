# rpsh-conformance: level=c1
# Scripts branch on the parts of $PSVersionTable.PSVersion.
$v = $PSVersionTable.PSVersion
"$($v.Major).$($v.Minor).$($v.Patch) [$($v.PreReleaseLabel)] [$($v.BuildLabel)]"
$v.Major.GetType().Name
$v.Major -ge 7
$v.ToString()
"$v"
$PSVersionTable.PSEdition
$PSVersionTable.Platform
