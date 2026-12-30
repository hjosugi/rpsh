# Run with the reference pwsh on Linux. Keep the order of -ListAvailable.
$ErrorActionPreference = 'Stop'
[System.Globalization.CultureInfo]::CurrentUICulture = 'en-US'
[System.Globalization.CultureInfo]::CurrentCulture = 'en-US'
$zones = Get-TimeZone -ListAvailable
$seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
$extra = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
foreach ($zone in $zones) {
    $null = $seen.Add($zone.Id)
    $windows = $null
    if ([TimeZoneInfo]::TryConvertIanaIdToWindowsId($zone.Id, [ref]$windows)) {
        $null = $extra.Add($windows)
    }
}
foreach ($line in Get-Content /usr/share/zoneinfo/tzdata.zi) {
    if ($line -match '^L \S+ (\S+)' -or $line -match '^Z (\S+)') {
        $null = $extra.Add($Matches[1])
    }
}
$rows = foreach ($zone in @($zones) + @(foreach ($id in $extra) {
    if (!$seen.Contains($id)) { Get-TimeZone -Id $id }
})) {
    @($zone.Id, $zone.BaseUtcOffset.Ticks, [int]$zone.SupportsDaylightSavingTime,
        $zone.DisplayName, $zone.StandardName, $zone.DaylightName,
        [int]$zone.HasIanaId, [int]$seen.Contains($zone.Id)) -join "`t"
}
$rows | Set-Content "$PSScriptRoot/../crates/rpsh-engine/assets/en-US/timezones.tsv" -Encoding utf8NoBOM
