# rpsh-conformance: level=c2
# Select-Object -Wait reads the whole upstream pipeline first.
(& { 1; 2; 3 } | Select-Object -First 1 -Wait) -join ','
(& { 1; 2; 3 } | Select-Object -Last 1 -Wait) -join ','
(1..5 | Select-Object -Skip 1 -Wait | ForEach-Object { $_ }) -join ','
