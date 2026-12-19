# Peripheral drivers

This crate adapts peripheral controllers to Xila device nodes.

## Power device features

- `power` enables the system power device adapter. The board controller
  reports its capabilities and handles power off, restart and sleep.
- `power_management` enables `power` and adds the sleep policy, statistics
  and wake commands. The task subsystem owns the policy and statistics.
  The board controller handles wake source selection. With this feature
  off, the five commands return `Unsupported`.

See the [power management documentation](../../documentation/power-management.md)
for the command interface.
