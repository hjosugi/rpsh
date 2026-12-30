# Run with the reference pwsh on Linux. Keep the order of -ListAvailable.
param([ValidateSet('en-US', 'ja-JP')][string]$Culture)
$ErrorActionPreference = 'Stop'
if (!$Culture) {
    # ICU resolves time zone display names using the process locale.
    foreach ($locale in 'en-US', 'ja-JP') {
        $lang = $locale.Replace('-', '_') + '.UTF-8'
        & env "LC_ALL=$lang" "LANG=$lang" "$PSHOME/pwsh" -NoProfile -File $PSCommandPath -Culture $locale
        if ($LASTEXITCODE) { throw "Failed to generate $locale time zones" }
    }
    return
}
if ([cultureinfo]::CurrentUICulture.Name -ne $Culture) { throw "Expected $Culture" }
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
$dir = "$PSScriptRoot/../crates/rpsh-engine/assets/$Culture"
$null = New-Item -ItemType Directory -Force $dir
$rows | Set-Content "$dir/timezones.tsv" -Encoding utf8NoBOM
