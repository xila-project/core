# xila-services

Packaged services: programs that Xila starts at boot and restarts by policy,
without a change to the board crate. The crate is `xila::services` with the
`services` feature of the `xila` facade, off by default. See
[decision record 0381](../../documentation/decisions/0381-start-packaged-services-from-one-file-each.md).

## Service files

Each regular file `/system/services/<name>.json` describes one service. The
supervisor reads at most 8 of them (`MAXIMUM_SERVICES`), in directory order.

```json
{
    "executable": "/applications/executables/sensor",
    "arguments": ["--interval", "60"],
    "restart": "on_failure",
    "network": ["connect", "resolve"]
}
```

| Key | Required | Meaning |
| --- | --- | --- |
| `executable` | yes | The absolute path of the program. |
| `arguments` | no | The arguments of the program. None by default. |
| `restart` | no | `never`, `on_failure` (the default: a status other than zero or a failed start) or `always`. |
| `network` | no | Network rights from `connect`, `listen` and `resolve` (decision record 0224). None by default. They have no effect on WebAssembly programs. |

Unknown keys are ignored. The supervisor logs and ignores a file that is
larger than 512 bytes, not written by root only or not a valid service. A
service runs as root, so the program and every directory of its path must be
written by root only, and none of them may be a symbolic link.

## Supervision

Call `services::start(context, parent)` one time, after the root file system
is mounted and after the board took the list of its runtime tasks for
`lifecycle::Supervisor`. Do not put the supervisor in that list: the shutdown
pipeline must stop the services before it commits storage. The board must
mount `/devices/standard_io/null`, `output` and `error`: they are the standard
streams of the services.

The back-off before restart `n` is `2^(n - 1)` seconds, at most 5 minutes. A
service with `on_failure` stays stopped until the next boot after 5 consecutive
restarts. A service with `always` has no limit
([decision record 0406](../../documentation/decisions/0406-restart-an-always-service-without-a-limit.md)).
A run of 60 seconds sets the count back to zero. After a
lifecycle request or a termination signal, the supervisor starts nothing and
returns when the services ended.

## Limitations

- A new file takes effect at the next boot.
- Services start at boot only, as root (core#1304), in no defined order.
