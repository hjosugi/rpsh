# Amortize process startup over repeated exact cmdlet lookups.
for ($i = 0; $i -lt 1000; $i++) {
    $name = (Get-Command Write-Output).Name
}
$name
