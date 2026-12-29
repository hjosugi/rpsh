# rpsh-conformance: level=c1
# The loop enumerators, switch flags and labels, and for steps.
for($i=0;$i -lt 2;$i++,$i){$i}
foreach($x in 1,2,3){ $x; $null = $foreach.MoveNext() }
switch(1,2,3){ default { $_; $null = $switch.MoveNext() } }
switch -r ('abc'){ '^a' {'regex'} }
switch -Exact ('a'){ 'a' {'exact'} }
switch -w ('abc'){ 'a*' {'wild'} }
switch -c ('a'){ 'A' {'no'} default {'case'} }
:s switch(1,2){ 1 {continue s} 2 {'two'} }
:s2 switch(1,2){ 1 {'one'; break s2} 2 {'never'} }
foreach($n in 1,2){ switch($n){ 1 {continue} 2 {'kept'} }; "after $n" }
