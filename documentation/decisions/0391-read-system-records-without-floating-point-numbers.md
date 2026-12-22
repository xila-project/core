# 0391. Read the system records without floating-point numbers

- Date: 2026-12-22
- Status: Accepted
- Issue: [Core #1085](https://github.com/xila-project/core/issues/1085)
- Related: [Core #987](https://github.com/xila-project/core/issues/987), [Core #1353](https://github.com/xila-project/core/issues/1353)

## Context

Core stores accounts, groups, settings and services in small JSON records. The
parser of `miniserde` always contains the conversion of numbers to `f64`. This
links a table of powers of ten and the software routines for double precision.
The writer of `miniserde` links the `zmij` crate for the same reason. No record
has a field with a fraction.

## Decision

Keep the JSON format and the derived traits of `miniserde`. Replace its parser
and its writer with `shared::json::from_str` and `shared::json::to_string`.

- The parser accepts at most two open arrays or objects, so its recursion needs
  a small stack and replaces the separate depth check of Core #987.
- A number with a fraction or an exponent, or outside the 64-bit integers, is
  an error in a known field. An unknown field accepts it.
- The tests compare the parser and the writer with `miniserde`.

## Impact on the design priorities

Measured on 2026-12-22 on Core `cfe0b719`, Rust 1.100.0, in bytes of flash
(`.text`, `.rodata` and `.data`):

| Image | Before | After | Difference |
| --- | ---: | ---: | ---: |
| Arduino Nano 33 BLE | 372,020 | 362,224 | -9,796 |
| Size probe, default features | 178,404 | 172,332 | -6,072 |

The static RAM does not change. An image that also calls `miniserde::json`
from Applications or Platforms holds both parsers and can grow.

## Alternatives that were rejected

- Keep `miniserde::json`. The cost is above.
- Use a line format for accounts and groups. Every writer of images must change
  at the same time.
- Ask for a feature in `miniserde` without floating-point numbers. Its trait has
  a function for `f64`, and the depth check would stay separate.

## Consequences

Core maintains a parser and a writer of about 330 lines. The fuzz targets of
the configuration and account records exercise the parser. A record with a
floating-point field cannot use this module.

## Review trigger

A record needs a fraction, or `miniserde` can leave out the conversion to `f64`.
