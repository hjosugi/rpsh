# rpsh-conformance: level=c2 LANG=ja_JP.UTF-8
(Get-TimeZone -Name '日本標準時').Id
(Get-TimeZone -Name '*日本*').Id
(Get-TimeZone -Name '日本夏時間').DisplayName
(Get-TimeZone -Id UTC,'Tokyo Standard Time',America/New_York).StandardName
(Get-TimeZone -ListAvailable)[0..4].Id
$tokyo = (Get-TimeZone -Id Asia/Tokyo).BaseUtcOffset
$tokyo.TotalHours
$tokyo.Microseconds
$tokyo.Nanoseconds
$tokyo.TotalMicroseconds
$tokyo.TotalNanoseconds
$diff = $tokyo - (Get-TimeZone -Id Asia/Kathmandu).BaseUtcOffset
$diff.ToString('hh\:mm')
