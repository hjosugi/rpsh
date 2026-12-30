# rpsh-conformance: level=c2
(Get-TimeZone).Id
Get-TimeZone -Id Asia/Tokyo,UTC,America/New_York,Asia/Kathmandu,Asia/Kolkata,Australia/Sydney | ForEach-Object {
    $_.Id
    $_.HasIanaId
    $_.DisplayName
    $_.StandardName
    $_.DaylightName
    $_.BaseUtcOffset.ToString()
    $_.BaseUtcOffset.TotalMinutes
    $_.SupportsDaylightSavingTime
}
(Get-TimeZone -Name 'Japan * Time').Id
(Get-TimeZone 'Japan Daylight Time').Id
(Get-TimeZone -ListAvailable | Where-Object Id -eq 'Asia/Tokyo').Id
(Get-TimeZone -Id 'Tokyo Standard Time').HasIanaId
(Get-TimeZone -Id UTC,NoSuchZone,Asia/Tokyo -ErrorAction SilentlyContinue).Id
try { Get-TimeZone -Id 'bad' -ErrorAction Stop } catch { $_.FullyQualifiedErrorId }
