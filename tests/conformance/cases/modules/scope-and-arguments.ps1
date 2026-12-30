# rpsh-conformance: level=c2
Import-Module ./module-fixture.psm1 -Force
Add-One -n 41
(Get-Command Add-One).CommandType
Remove-Module module-fixture
Test-Path function:Add-One
