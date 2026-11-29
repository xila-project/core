# 0223. Register relocated image symbols through the GDB JIT interface

- Status: Accepted
- Date: 2026-11-28
- Source: Recorded ([Core #923](https://github.com/xila-project/core/pull/923))
- Crates: xila-native-loader, xila-executable
- Review trigger: Hardware debugging exposes an address or memory cost that the compact symbol file cannot handle.

## Context

The GNU Debugger (GDB) needs the runtime addresses of functions in images that
the loader maps after firmware startup. On split-bus targets, one offset cannot
describe all sections.

## Decision

Make automatic registration optional with `gdb-jit`. Use the GDB just-in-time
(JIT) interface to publish a compact ELF symbol file for each mapped image. Use
the runtime address of each section. Remove the registration before releasing
its memory.

## Impact on the design priorities

- The Cortex-M4F measurement found 16 bytes of static RAM and 4 extra bytes per
  image handle. Example registrations used 9,586 to 13,572 bytes each.
- A minimal Cortex-M4F release link used 5,147 more bytes of flash with
  registration enabled.
- Processor time is not measured.
- A critical section protects registration and removal. An allocation failure
  does not stop the application load.
- GDB can discover symbols without a manual base address.

## Alternatives that were rejected

Reject keeping an entire copy of each application ELF for the debugger. Keep
only mapped sections and the sized function and object symbols defined in them.

## Consequences

The symbol file omits source lines and unwind information. GDB testing passed on
Linux x86-64 with GDB 16.3 in batch mode. Hardware debugger sessions with OpenOCD
or probe-rs remain unverified (Core #923).

## References

- [Debugger registration and measurements](https://github.com/xila-project/core/pull/923)
- [Original request with the measurement goal](https://github.com/xila-project/core/issues/722)
- [Debugger feature contract](https://github.com/xila-project/core/blob/9192cac4/libraries/native_loader/README.md#gdb-symbol-registration)
