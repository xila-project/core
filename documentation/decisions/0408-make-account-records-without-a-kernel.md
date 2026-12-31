# 0408. Make account records without a running kernel

- Status: Accepted. [0456](0456-save-persistent-data-completely-or-not-at-all.md) supersedes the private group record.
- Source: [Core #1079](https://github.com/xila-project/core/issues/1079)
- Date: 2026-12-24
- Crates: `xila-authentication`
- Review trigger: A tool needs more than one account in an image, or a password hash instead of a password.

## Context

A developer command line must put an account into a file system image. The
account operations need a running kernel: a virtual file system, a task and a
random device. A second implementation of the record format in the tool would
drift from the format that start-up reads.

## Decision

Add the optional `offline_records` feature to `xila-authentication`. One
synchronous function gives the paths and the content of the account record and
of the private group record. It uses the serialization and the password
derivation of the account operations. The caller supplies the random salt
bytes. The caller writes the files and creates the home directory.

The function makes the first account of an image, with the first identifier.
It does not read an image, so it cannot find a free identifier.

A test compares the records with the records of the account operations, byte
for byte. A second test loads them into a new system and logs in.

## Alternatives that were rejected

- The tool writes the format itself. The two implementations would drift.
- The tool starts a kernel on the host to create the account. It links far
  more code for two small files.

## Impact on the design priorities

Firmware does not enable the feature. It then contains no code and no static
data for this function.

## Consequences

Core owns the account record format, also for images. The caller must give the
records to root and must not give other users access to them, because the
account record contains the password hash.
