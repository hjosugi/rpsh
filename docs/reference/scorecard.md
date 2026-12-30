# Compatibility scorecard

CI requires **354 of 354** recorded scripts to match the reference.
The table counts scripts in the test contract. Check the [CI results](https://github.com/hjosugi/rpsh/actions/workflows/ci.yml) for actual passes on each platform.

| Area | Required | Scripts |
|---|---:|---:|
| cmdlets | 143 | 143 |
| contract | 11 | 11 |
| expr | 15 | 15 |
| lang | 105 | 105 |
| modules | 8 | 8 |
| native | 32 | 32 |
| ops | 8 | 8 |
| pipeline | 24 | 24 |
| stmt | 8 | 8 |

## Upstream inventory

These are manually tracked rows. A partial command can have several working parameter sets.

| Surface | Platform | Done | Partial | Todo | N/A |
|---|---|---:|---:|---:|---:|
| aliases | linux-x64 | 111 | 0 | 13 | 0 |
| ast-nodes | linux-x64 | 0 | 4 | 70 | 0 |
| commands | linux-x64 | 1 | 149 | 148 | 0 |
| dynamic-parameters | linux-x64 | 0 | 0 | 19 | 0 |
| error-ids | linux-x64 | 0 | 0 | 11 | 0 |
| ets-members | linux-x64 | 0 | 0 | 112 | 0 |
| experimental-features | linux-x64 | 0 | 3 | 0 | 0 |
| format-views | linux-x64 | 0 | 4 | 235 | 0 |
| keywords | linux-x64 | 0 | 1 | 51 | 0 |
| operators | linux-x64 | 58 | 0 | 16 | 0 |
| parameters | linux-x64 | 167 | 325 | 1584 | 0 |
| providers | linux-x64 | 0 | 1 | 4 | 0 |
| token-kinds | linux-x64 | 157 | 0 | 0 | 0 |
| type-accelerators | linux-x64 | 0 | 13 | 89 | 0 |
| variables | linux-x64 | 0 | 8 | 45 | 0 |
| verbs | linux-x64 | 0 | 0 | 100 | 0 |

The upstream Pester pass rate is unmeasured. See the [Pester plan](../07_pester_plan.md).
