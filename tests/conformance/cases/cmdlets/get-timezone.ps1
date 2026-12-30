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
[pscustomobject]@{Id='Asia/Tokyo'} | Get-TimeZone | ForEach-Object Id
(Get-TimeZone -Id UTC | Get-TimeZone).Id
('Japan Standard Time' | Get-TimeZone).Id
Get-TimeZone -Id Asia/Tokyo | ConvertTo-Json -Compress
try { Get-TimeZone -Id UTC -ListAvailable } catch { $_.FullyQualifiedErrorId }
try { Get-TimeZone -Id UTC -Name UTC } catch { $_.FullyQualifiedErrorId }
try { 'UTC' | Get-TimeZone -Id UTC -ErrorAction Stop } catch { $_.FullyQualifiedErrorId }
try { Get-TimeZone -Id '' -ErrorAction Stop } catch { $_.FullyQualifiedErrorId }
Get-Command Get-TimeZone -Syntax
(Get-Help Get-TimeZone).Name
(Get-TimeZone -Id UTC) -is [TimeZoneInfo]
(Get-TimeZone -Id America/New_York).BaseUtcOffset | ConvertTo-Json -Compress
$j = (Get-TimeZone -Id Asia/Tokyo).BaseUtcOffset
$n = (Get-TimeZone -Id America/New_York).BaseUtcOffset
$j.Subtract($n).TotalHours
$j.Add($n).TotalHours
(Get-Date '2026-01-01 00:00:00').Add($j).Hour
(Get-Date '2026-01-01 00:00:00').Subtract($j).Day
