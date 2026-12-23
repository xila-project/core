# 0396. Bind terminal interrupts to task registrations

- Status: Accepted
- Date: 2026-12-23
- Issue: [Applications #572](https://github.com/xila-project/applications/issues/572)
- Related: [Checked task signals](0382-check-the-owner-before-signaling-a-task.md)

## Context

A command can run without reading standard input. The console must know
which task to interrupt. The task manager can reuse a numeric identifier
after a task exits. The owner of a live task can also change.

## Decision

Use a nonzero task generation for the terminal control. Reserve zero to clear
the selection. Check the caller from the executor waker. Check both generations
and the owner again at delivery. A numeric task identifier can be reused.

The shell selects its own registration for a command. Only a task that selects
itself can include its pipeline. Each stage and executable opts in from its
own task. A program that runs under another identity does so after the grant.
This avoids giving the caller permission to send arbitrary signals to that
identity. A background task does not opt in. Adoption clears the link.

## Alternatives

- A numeric task identifier can select a different task after reuse.
- A permission check only at selection would accept an owner change.
  Recheck both the caller and the target before each delivery.
- A separate reader in the shell could consume passwords or raw data.
  Leave input processing in the console.

## Cost

The task manager walks the task table on an interrupt. It allocates no queue.
The feature adds one Boolean field per task. The Cortex-M Core probe used
172696 bytes of flash with the feature off and 173760 bytes with it on.
Both builds used 140 bytes of static RAM. The probe exercises the task
methods. It excludes the console and shell.

## Limits

Tasks must check their signals. A format handler that launches its own task
must explicitly support the launch option.
