# rpsh-conformance: level=c2
# Get-SecureRandom chooses from the same shapes as Get-Random.
(Get-SecureRandom).GetType().FullName
(Get-SecureRandom -Maximum 1)
(Get-SecureRandom -Minimum 5 -Maximum 6)
(Get-SecureRandom -InputObject 42 -Count 1)
(Get-SecureRandom -InputObject @(7) -Shuffle)
(Get-SecureRandom -InputObject @(1) -Count 1).GetType().FullName
(Get-SecureRandom -Maximum 1).GetType().FullName
