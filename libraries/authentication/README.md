# Authentication

Authentication loads user and group records and checks account passwords.
It reads the records from `/system/accounts/users/` and
`/system/accounts/groups/`.

## Accounts without a password

An empty `hash` permits first-password setup. The seeded `administrator`
uses this state. Login returns `PasswordNotSet` until the user sets a
password. A record from an older image with a hash of the empty password
also permits first-password setup after the user enters an empty password.

The reserved `hash` value `!` disables login. Authentication,
first-password setup, and password changes return `LoginDisabled`.
The account keeps its identifier and can own files or run tasks started by
trusted system configuration. The users manager also exposes its login state
so that commands that grant identities can refuse it.

## Duplicate user identifiers

The loader keeps the first account in directory order for a duplicate
identifier. It logs the identifier of each duplicate record it skips and
continues to load the other accounts. The skipped record stays on disk. It
cannot grant a session or change the password for the registered account.

The loader reads the disabled-login flag from the account hash when it loads
the record. The flag stays in the users manager for callers that grant
identities.

The built-in root identity does not accept credentials from an account file.
