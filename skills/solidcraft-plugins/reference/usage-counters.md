# Usage counters in bounded searches

For bounded searches, regenerate bindings from the current WIT and call
`control.usage()` between candidates. It returns `fuel-used`, `fuel-limit`,
`host-calls-used`, `host-calls-limit`, `elapsed-ms` and `deadline-ms`; these are
live counters and effective limits, shared with the final run report. Elapsed
time excludes host work. The query spends no host call (like `cancelled`), but
guest instructions still cost fuel. Leave enough fuel to return the best result.
The additive function keeps `control@0.2.0`; older components still run unchanged.
