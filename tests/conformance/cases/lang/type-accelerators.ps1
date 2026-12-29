# rpsh-conformance: level=c1
# Type accelerators name the .NET types, and tables and blocks are operands.
"$([datetime].FullName) $([guid].FullName) $([float].FullName) $([hashtable].FullName) $([ordered].FullName) $([psobject].FullName) $([switch].FullName) $([xml].FullName) $([regex].FullName) $([ref].FullName)"
@{a=1} -is [hashtable]
$x=@{a=1}; $x -is [hashtable]
[ordered]@{a=1} -is [System.Collections.IDictionary]
