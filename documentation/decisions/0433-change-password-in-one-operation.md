# 0433. Check the current password and set the new one in one operation

- Status: Accepted
- Source: [Core #1525](https://github.com/xila-project/core/issues/1525)
- Date: 2026-12-25
- Crates: xila-authentication
- Review trigger: a caller needs to limit repeated attempts inside Core instead of the caller, or a board enables a second account record backend.

## Context

`xila-authentication` had no operation that checks the current password and sets a new password together. Callers had to run `authenticate_user` and then `change_user_password`. Between the two calls, an administrator could rename the account and give its old name to another account, or replace the password. The second call looked up the account by name and wrote the new password without checking the current password again.

## Decision

Add `authentication::user::verify_and_change_user_password(context, user_identifier, current_password, new_password)`.

- The function refuses an empty new password before it takes `ACCOUNT_MUTATIONS`. The built-in root identity has no account record, so its password cannot change.
- It takes `ACCOUNT_MUTATIONS` once and keeps it until the atomic replacement finishes.
- It resolves the account name from `user_identifier` after it takes the lock, so a rename cannot redirect the operation to another account.
- It reuses `check_login`, `verify_password` (extracted from `authenticate_user`) and `replace_user_password` (extracted from `change_user_password`). It does not duplicate password verification or hashing.
- It refuses a record whose identifier does not equal `user_identifier`: the record must have the name of `user_identifier`, and `check_login` needs the identifier of that name.
- It relies on `atomic_write` so each error and each power cut leaves the previous password or the new password, never a partial record.
- It relies on `password_matches` and `hash_password` to clear derived and encoded secret buffers with `wipe_bytes`.
- The retry limit stays in the caller, such as `xila-shell-authentication` in Applications.

## Alternatives that were rejected

- Comparing the account name a second time in Applications. The lock wait happens inside Core, so the race window remains.
- Accepting the race window. The operation is small and the future `passwd` command needs the same guarantee.

## Impact on the design priorities

- RAM and flash memory: no static RAM is added. The function shares `check_login`, `verify_password` and `replace_user_password` with the existing operations. No board calls it yet, so the linker removes it from firmware images.
- CPU time: no change to existing paths. The new function acquires the lock once instead of twice.
- Security: removes the time-of-check to time-of-use race between verifying the current password and replacing it. Callers still enforce the retry limit.
- Maintainability: one shared path for password verification and one shared path for password replacement.

## Consequences

- Applications can update `change_own_password` and the future `passwd` command to call `verify_and_change_user_password` once a Core release contains it.
- Callers must keep their retry limit around `verify_and_change_user_password`.
