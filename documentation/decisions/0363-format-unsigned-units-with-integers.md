# 0363. Format unsigned units with integers

- Status: Proposed
- Date: 2026-12-08
- Source: [Core #1162](https://github.com/xila-project/core/issues/1162)
- Crates: `xila-shared`, `xila-graphics`
- Review trigger: A caller needs integer formatting for negative values or negative prefix exponents.

## Context

The file browser converted file sizes to double precision before it displayed
them. The shell and Settings also convert byte counts to floating point.
These conversions can lose precision and link software double precision
arithmetic and formatting on boards that lack double precision hardware.

## Decision

Use `IntegerUnit` to format unsigned counts. Select the decimal prefix from
the original count. Display exact multiples without decimals. Round other
counts to two decimal places. At an exact halfway value, round to the even
last digit. Keep the file browser's existing prefix choices.

Keep the `Unit` API for inputs that use the floating point path. A separate
formatter preserves its conversion contract and lets the linker discard that
path when all callers use integer formatting.

## Consequences

Rounding uses the exact count. For example, 1,015 bytes displays as
`1.02 kB`. The previous floating point calculation could round it to
`1.01 kB` because the quotient was slightly below 1.015.
An integer count just below a prefix boundary keeps its original prefix.
The shell and Settings can use this formatter after they update Core.
See [Applications #407](https://github.com/xila-project/applications/issues/407).

A shell-only formatter would remove the floating point dependency only
from that command. The shared formatter also serves the file browser and
other byte count displays.
