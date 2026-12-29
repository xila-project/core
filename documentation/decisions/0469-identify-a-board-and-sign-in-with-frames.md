# 0469. Identify a board and sign in with frames

- Status: Accepted
- Date: 2026-12-28
- Source: Recorded ([Core #1671](https://github.com/xila-project/core/issues/1671), [Core #1248](https://github.com/xila-project/core/issues/1248))
- Crates: `xila-console-protocol` (Core), the `transfer` executable and the command line shell (Applications), `xila-tools-console` (Tools)
- Updates: [0347. Transfer files over the console](0347-transfer-files-over-the-console.md), [0370. Share the console protocol](0370-share-the-console-protocol.md), [0435. Negotiate the console protocol version range and tag digests](0435-negotiate-console-protocol-version-and-tag-digests.md)
- Review trigger: the console protocol runs over a network, a board verifies its firmware at boot, or a session gets fewer rights than root.

## Context

A browser page or another host tool cannot manage a board in a reliable way with version 4:

- No message gives the identity of the board or of its firmware.
- The host must log in to the shell and read English prompts. A translated image has other text, and a program can print the same text.
- The responder ignores a request that it does not know, so the host waits for a time limit.
- No answer names its request. A host cannot repeat a request, because the board can have done it already. One lost byte stops an upload of some minutes.

After the first release, each board in use needs the old behaviour too. The change is thus made before 0.1.

## Decision

Move the console protocol to version 5 with no support for version 4.

### Messages

| Message | Kind | Fields | Answer |
|---|---|---|---|
| `Describe` | `0x0B` | none | `Property` frames, then `Done` |
| `Authenticate` | `0x0C` | user name, password | `Welcome` with the new state |
| `CreateFirstAccount` | `0x0D` | user name, password | `Welcome` with the new state |
| `Enable` | `0x0E` | none | `Welcome` with the new state |
| `Welcome` | `0x81`, changed | version, session state, largest data, services | |
| `Exited` | `0x88`, changed | status `i32`, output size `u32` | |
| `Property` | `0x8A` | identifier `u8`, value (text) | |

- **Session state.** One byte of `Welcome` replaces the byte that told only whether the user is privileged. The host needs it to select the next request: `AccountRequired`, `SignInRequired`, `Disabled`, `Unprivileged` or `Privileged`.
- **Output of a program.** The answer to `Run` is `Done`, `Data` (zero or more), then `Exited`. The program has the null device as input and a pipe as output and error output. The host can thus tell the output from the log. The responder does not send the output again, so a damaged or lost frame leaves a gap. `Exited` thus has the number of the output bytes that the responder sent. The number continues at 0 after `u32::MAX`. The host compares it with the number of the bytes that it received, and tells the person when the output is not complete.
- **Properties.** `property.rs` lists the identifiers. The host ignores an unknown identifier, so a new property needs no new version. A value is text for a program and is never translated. The name of the user is a property and not a field of `Welcome`, so the layout of `Welcome` stays small. The board sends it only after the sign-in: a host that started `transfer serve` in the shell of a person does not know it.
- **Unknown requests.** The responder answers a frame with a correct checksum and an unknown content with `Failure(InvalidRequest)`. A later version can thus add a request, and the host knows at once that a board does not have it.
- **Failure codes.** `AuthenticationFailed` is new. It is also the answer when there were too many attempts. `NoSpace` is new too. The person can remove a file or an application when the storage is full, so the host must know this case. The text of `Failed` can be translated, and a program cannot use it. An unknown code decodes to `Failed`.
- **Test vectors.** `vectors.txt` has a frame for each message, for implementations in other languages. It does not have the messages of the `debugging` feature.

### Numbered requests

The first byte of each frame is a number. Each frame of an answer has the number of its request. The number 0 is for a message that is not an answer: the `Welcome` that `transfer serve` sends when it starts.

The responder keeps the number of the last request and the last frame of its answer. A frame with the same number is a repeat: the responder sends this frame again and does nothing else. Each request thus has an effect one time only, and a repeated `Authenticate` is one attempt. The host ignores an answer with another number, so a late answer never counts for the next request.

`Hello` can come from a new host, which starts to count again. It is thus never a repeat, and it replaces what the responder keeps. If not, the first `Remove` of a new host could get the `Done` of the old one.

The number and the layout of `Hello` and `UnsupportedVersion` stay the same in each later version, so that the negotiation works.

### Sign-in and rights

A login shell that reads `Hello` at its prompt starts the responder in a locked state. No shell stays open.

- Two requests open a session: `Authenticate`, and `CreateFirstAccount` when no account exists.
- `Authenticate` checks the password in the same request, with the check, the retry limit and the delays of the login in the shell and of `sudo`. A member of the group `sudo` can thus have a session of root without a second question. This is the session that `sudo transfer serve` gives to the same person.
- Another user has a session with the identity of this user and the state `Unprivileged`. It can read what the user can read, and cannot write, remove or run.
- The rights belong to the session only. The session is one task, and its identity ends with this task. Only a program that the user started with `Run` can have the identity of root after that.
- A board cannot see that a person removed the cable. A signed-in session thus ends after 10 seconds without a request. This is the largest time in which the next person on the cable can use an idle session. During `Read`, `List` or `Run`, the 10 seconds start at the end of the request, because the responder does not read a request before that.
- The marker file of record 0347 stays. `Enable` creates it for a member of `sudo`. This person can already create it in the shell.
- `transfer serve` does not change: a session that a user starts in the shell keeps the identity of this user, and ends after 60 seconds without a request.

### Requirements for the responder

Each rule needs a test.

1. Before the sign-in, do not use the identity of the task or of the parent task. The login shell runs as root.
2. Before the sign-in, refuse each request except `Hello`, `Describe`, `Authenticate`, `CreateFirstAccount` and `End`. `Describe` gives no storage values and no account names. The services in `Welcome` are empty.
3. Without the marker file, a signed-in session is in the state `Disabled`. Refuse each request except `Hello`, `Describe`, `Enable` and `End`. `Describe` gives the same values as before the sign-in: a refusal would protect nothing, because everybody gets them before the sign-in. The services are empty. `Enable` needs a member of `sudo`.
4. After the sign-in, refuse `Authenticate` and `CreateFirstAccount` without a check of the password.
5. Refuse `Authenticate` with the same code, the same text and the time of a wrong password for an unknown account, a wrong password, a disabled login and an account without a password.
6. Count each refused name in the same way for the retry limit. The login in the shell does not count an account without a password. If the responder does the same, only this account never reaches the limit. The limit also forgets the count of an invented name before the count of an account. Give a refusal by the limit the same code, the same text and the same time as each other refusal.
7. Create the first account with `authentication::user::create_first_user` and sign in with it. The check for an account and the creation are one operation under the lock of the accounts, so one of two requests at the same time is refused. Refuse a password that `Password::is_valid_for_new_account` does not accept: a login prompt cannot read a control character, and discards a line that starts with the prefix of a frame. The host does the same check before it sends the password. Refuse an invalid user name or password with `InvalidRequest`, so that the host can tell it from another failure.
8. Answer the `Hello` that started the responder, with its number.
9. Keep nothing at the start. Treat the number of the last request as a repeat, except for `Hello`, which replaces the kept number and frame.
10. Refuse a request with the number 0 with `InvalidRequest`.
11. Answer an unknown request with `InvalidRequest`. Do not answer a damaged frame.
12. `Hello` in a session only gives the state and starts the time again. An open write continues.
13. End a signed-in session after 10 seconds without a request, and the locked state after 60 seconds. End each session with `End`, with Control+C and when the console closes.
14. Before the sign-in, overwrite the line buffer and the block of input bytes after each frame, also after a damaged one. At the end, overwrite them and the kept frame. The kept frame can have the data of a private file.

### Requirements for the login shell

Each rule needs a test.

1. Recognise a complete and valid `Hello` at each prompt, also at the prompts of a new password. If not, a host that repeats `Hello` could set a frame as the password of a new account.
2. Give this `Hello` to the responder. Show the prompt again when the responder ends.
3. Discard and overwrite each other line that starts with the prefix of a frame. Do not use it as a name or as a password.

### Requirements for the host

1. Start with `Hello`. Do not repeat a request that was sent before it.
2. Give each request the number after the one before, from 1 to 255, then 1 again. Ignore an answer with another number.
3. Without an answer, send the same frame again after 3 seconds, with the same number. The last frame of `List`, `Read` and `Describe` is not the complete answer: send these with a new number, also when a frame of the answer is damaged.
4. Send `Run` again only with the same number, and only when a damaged frame can be the last frame of the answer: no correct frame came in the 3 seconds after it. The responder then sends its last frame again, `Exited` or `Failure`, and does not start the program a second time. This is true only for the responder that received the first frame. A responder that starts later does not know the number, and starts the program if the session permits it. A repeat with a new number would start the program again. Send no other frame before `Exited`. The responder reads no request while the program runs, so a repeat waits in the input of the console, and a program of root can open this input and read each byte. If the `Done` of `Run` is lost, wait for `Data` or `Exited`, or send Control+C. A board that restarts during the program sends no frame, so give `Run` a time limit without output. Do not use a frame of the console as proof of what a program did: a program of any user can write false frames.
5. Send `Authenticate` and `CreateFirstAccount` only after a `Welcome` of the locked state, and immediately after a `Hello`. The terminal echoes each byte at the prompt for the user name before the shell has the line, so a password that arrives there goes back to the host. The line editor of `xila-drivers-core` also stops the echo of a line after the prefix of a frame. This does not protect a frame that comes after other text on the same line.
6. While a session is open, send `Hello` every 3 seconds when no request waits for an answer.
7. When there is no answer to `End`, take the session as ended.
8. On a serial bridge, refuse a user name and a password that do not fit in a frame of 256 characters, with a clear message.
9. Overwrite the line buffer after a frame with a password.

### Passwords

- A password is a type without debug text, `Password`.
- `LineDecoder` overwrites its buffer when it loses a line (Control+C, a line that is too long, a new prefix in a frame) and when it is dropped. `encode_frame` overwrites its line after an error. An event with a frame borrows the buffer, so the caller overwrites it with `LineDecoder::erase`.
- The buffers of the terminal and of the drivers are not covered, as for a password that a person types.
- A user name has at most 32 bytes, the limit of a new account. A password has at most 256 bytes, the limit of the login in the shell.

## Impact on the design priorities

- RAM: no static RAM. `MAXIMUM_LINE` increases from 696 to 700 bytes for the number, in each of the two line buffers of a session. The largest data field stays at 512 bytes. `erase` needs no buffer on the stack.
- Flash memory: 528 bytes more than version 4 for the codec. The table gives the bytes over a build without the crate, measured with `mise run size:probe -- --console-protocol` on 2026-12-28 (`thumbv7em-none-eabihf`, Rust 1.100.0, Clang 22.1.8).
- CPU time: one more overwrite of 700 bytes for each frame before the sign-in.
- Security and stability: a program without an account can now send frames to the board. The decoder does not allocate, each field has a limit, and the fuzz target `console_protocol` covers the frames and the login line. A person with the cable can already write other firmware ([Platforms #350](https://github.com/xila-project/platforms/issues/350)).
- Maintainability: the codec gets five message kinds and one number. The host no longer needs text patterns.

| Build | Version 4 (bytes) | Version 5 (bytes) | Difference |
|---|---:|---:|---:|
| Console and file transfer | 3,676 | 4,204 | +528 |
| Console, file transfer and debugging | 5,152 | 5,888 | +736 |

## Alternatives that were rejected

- JSON output of the commands. It shares the console with the log, has no checksum, and each command needs an encoder.
- Messages for packages and settings. They copy the record formats into Core. The host reads and writes the versioned files with `Read` and `WriteBegin`.
- A file with the identity that the board writes at each start. It writes the flash memory at each start and is wrong after an interrupted update.
- Fixed English prompts. They stop with a translated image, and a program that prints `Password: ` can imitate the prompt.
- `Done` as the answer to `Authenticate`, then a second `Hello`. The host needs the new state after each of the three requests, and `Welcome` has it.
- An offset in `WriteData` and an answer with the new offset. It protects only one request: a late `Failure` or `Done` still counts for the next one. It also needs one more message. The codec had 4,220 bytes with the offset and has 4,204 bytes with the numbers.
- A data field of 511 bytes, which keeps the line at 696 bytes. It saves 8 bytes for the time of a session, and each read and write of a file is then not aligned to 512 bytes.
- The end of a session when a USB board loses its host. The console driver does not report this now, and a serial bridge cannot report it.
- A session without the marker file for each user who signs in. Record 0347 keeps this decision on the board.

## Consequences

- Breaking change before 1.0. Applications, Tools, Platforms and the website change at their next update of Core. Version 4 and version 5 do not understand each other, not even to negotiate: the host gets no answer. No released board has version 4.
- Do not publish a release between this change and the changes of Applications and Tools.
- A serial bridge can queue only 256 characters. A frame with a long user name and a long password does not fit.
- A user with an account but without a password must set the password in the shell first.

## References

- [`libraries/console_protocol`](../../libraries/console_protocol/README.md)
