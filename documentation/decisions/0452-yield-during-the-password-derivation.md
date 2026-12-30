# 0452. Yield during the password derivation

- Status: Accepted
- Source: [Platforms #591](https://github.com/xila-project/platforms/issues/591)
- Date: 2026-12-26
- Crates: xila-authentication
- Review trigger: a board measurement shows that 64 rounds take more than 5 ms at 240 MHz, a board uses a hardware digest, or the `pbkdf2` crate can stop between two rounds.

## Context

[Decision 0361](0361-derive-account-passwords-with-pbkdf2.md) derives a password with 2,000 rounds of PBKDF2 in one executor poll. No other task of the executor runs during this time. From the instruction count of that decision, 2,000 rounds take about 0.51 s at 64 MHz and about 136 ms at 240 MHz. The largest accepted count, 8,192 rounds, takes about four times longer. These durations are calculated, not measured on a board.

## Decision

- Derive in parts of 64 rounds, and call `task::yield_now` between two parts. One part takes about 4 ms at 240 MHz and 16 ms at 64 MHz.
- Calculate the rounds in `xila-authentication` with the HMAC of the `pbkdf2` crate. The crate has no function that stops between two rounds. Xila still contains no implementation of a cryptographic primitive.
- Keep the algorithm, the round count and the record format of decision 0361.
- Erase the state when the future is dropped between two polls. A type with a `Drop` implementation holds the last round and the derived bytes. The `zeroize` feature of `sha2` erases the key state and its buffer.
- Check again in `authenticate_user`, after the derivation, that the account is registered and not disabled. This function does not hold `ACCOUNT_MUTATIONS`, and before this change no task could change the account during the derivation. The feature `user_management` gates this check, because only that module deletes or disables an account.
- Keep `ACCOUNT_MUTATIONS` during both derivations of `verify_and_change_user_password` ([decision 0433](0433-change-password-in-one-operation.md)). Each function of the crate that changes an account waits for this lock, so no such change can occur between the check and the save. This function already waited for the file system and the random device under the lock.
- Run the derivation of `offline::create_account_records` to its end with `task::block_on`. A host tool calls this function without an executor.
- Export `derive_for_nothing`, which does the work of the check of a wrong password and drops the result. A login that refuses without a check calls it. The check of a damaged hash or salt also does a derivation. Thus each refusal takes the same path.

A caller must not hold a lock that another task takes with `task::block_on`. The present callers hold `ACCOUNT_MUTATIONS` or no lock. `ACCOUNT_MUTATIONS` is an asynchronous lock, and its holders already yield during file operations.

## Alternatives that were rejected

- Fewer rounds. This makes a password guess faster on a stolen record.
- A yield after each round. It adds 1,999 executor passes to each login.
- A task on another core. Most boards have one core, and the firmware of the ESP32 uses one ([Platforms #201](https://github.com/xila-project/platforms/issues/201)).

## Impact on the design priorities

- RAM: no static RAM. The state between two polls moves from the stack to the future of the login: about 250 bytes on a 32-bit target. This is an estimate from the types, not a measurement.
- Flash memory: the first version added 848 bytes to the `default` build of the size probe, 864 bytes to `graphics` and 616 bytes to `multicast_dns` (26 December 2026, `thumbv7em-none-eabihf`). One function for the HMAC of all rounds and the feature gate of the second account check then decreased the code. The size check of the pull request gives the present value.
- CPU time: 31 more executor passes for each derivation. A login takes longer when other tasks have work.
- Security: the derived bytes do not change. The test vector of decision 0361 checks this. A new password that an administrator sets during a check does not stop that check.
- Maintainability: about 30 lines replace one call of the `pbkdf2` crate.

## Consequences

- The watchdog supervisor and the console run during a login.
- An account change waits longer when another task uses the processor during `verify_and_change_user_password`.
- Password checks of two accounts can overlap. The retry limit of the logins already refuses a second check of the same account.
