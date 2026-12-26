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
| `network` | no | Network rights from `connect`, `listen` and `resolve` (decision record 0224). None by default. A service without `connect` cannot open the devices in `/devices/network`, for example the HTTP and MQTT clients (decision record 0429). For a WebAssembly program, only `connect` has an effect. |

Unknown keys are ignored. The supervisor logs and ignores a file that is
larger than 512 bytes, not written by root only or not a valid service. The
program and every directory of its path must be written by root only, and none
of them may be a symbolic link.

## User of a service

A service never runs as root. The services `<package>.<service>.json` of one
package have one user, with a number from 60001 to 64999 and no login. The
service `<service>.json` has its own user. The supervisor creates the home
`/users/service.<package>` before the first start. The owner of this directory
is the record of the user, so keep the directory for as long as files of the
user exist. The program must be executable for all users. The files and the
devices that a service can open are in
[decision record 0410](../../documentation/decisions/0410-run-each-packaged-service-as-its-own-user.md).

## Supervision

Call `services::start(context, parent)` one time, after the root file system
is mounted and after the board took the list of its runtime tasks for
`lifecycle::Supervisor`. Do not put the supervisor in that list: the shutdown
pipeline must stop the services before it commits storage. The board must
mount `/devices/standard_io/null`, `output` and `error`.

The back-off before restart `n` is `2^(n - 1)` seconds, at most 5 minutes. A
service with `on_failure` stays stopped until the next boot after 5 consecutive
restarts. A service with `always` has no limit
([decision record 0406](../../documentation/decisions/0406-restart-an-always-service-without-a-limit.md)).
A run of 60 seconds sets the count back to zero. After a
lifecycle request or a termination signal, the supervisor starts nothing and
returns when the services ended.

## Messages of a service

The standard input of a service is `/devices/standard_io/null`. With the feature
`services_log` of `xila`, each line of its output and of its error output becomes a
record of `/devices/log`, with the level information. The source of the record is
the user of the service, `service.<package>`, or `service.<user identifier>` if this
name has more than 48 bytes. The service cannot change it. The contract of the
device, in `devices/src/log.rs`, gives the limits of a line and of the number of
lines.

Without the feature, or if the board does not mount the device, the messages go to
`/devices/standard_io/output` and `error`, thus to the console. See
[decision record 0444](../../documentation/decisions/0444-send-packaged-service-output-to-the-log.md).

## Limitations

- The services of one package have the same source in the log.

- A new file takes effect at the next boot.
- Services start at boot only, in no defined order.
