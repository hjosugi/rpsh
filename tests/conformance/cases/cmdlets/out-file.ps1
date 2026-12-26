# rpsh-conformance: level=c2
# Out-File path binding, encoding, append, force, no-clobber and formatting.
$files = 'rpsh-of-positional.txt', 'rpsh-of-path.txt', 'rpsh-of-filepath.txt',
    'rpsh-of-default.txt', 'rpsh-of-append.txt', 'rpsh-of-force.txt',
    'rpsh-of-noclobber.txt', 'rpsh-of-format.txt', 'rpsh-of-lines.txt'
foreach ($name in $files) {
    if (Test-Path $name) { Remove-Item $name }
}
'one' | Out-File rpsh-of-positional.txt
'path' | Out-File -Path rpsh-of-path.txt
'alias' | Out-File -FilePath rpsh-of-filepath.txt
(Get-Content rpsh-of-positional.txt) -join ','
(Get-Content rpsh-of-path.txt) -join ','
(Get-Content rpsh-of-filepath.txt) -join ','
'abc' | Out-File rpsh-of-default.txt
"default=" + ((Get-Content rpsh-of-default.txt -AsByteStream) -join ',')
Get-Content rpsh-of-default.txt
'first' | Out-File rpsh-of-append.txt
'second' | Out-File rpsh-of-append.txt -Append
(Get-Content rpsh-of-append.txt) -join ','
'old' | Out-File rpsh-of-force.txt
Set-ItemProperty -Path rpsh-of-force.txt -Name IsReadOnly -Value $true
'new' | Out-File rpsh-of-force.txt -Force
(Get-Item rpsh-of-force.txt).IsReadOnly
Get-Content rpsh-of-force.txt
Set-ItemProperty -Path rpsh-of-force.txt -Name IsReadOnly -Value $false
'keep' | Out-File rpsh-of-noclobber.txt
try {
    'replace' | Out-File rpsh-of-noclobber.txt -NoClobber -ErrorAction Stop
} catch {
    $_.FullyQualifiedErrorId
    $_.Exception.GetType().FullName
    $_.Exception.Message
}
Get-Content rpsh-of-noclobber.txt
'one', 'two', 3 | Out-File rpsh-of-lines.txt
(Get-Content rpsh-of-lines.txt) -join ','
[pscustomobject]@{ Name = 'a'; Value = 1 },
[pscustomobject]@{ Name = 'b'; Value = 2 } | Out-File rpsh-of-format.txt
Get-Content rpsh-of-format.txt
foreach ($name in $files) {
    if (Test-Path $name) { Remove-Item $name }
}
