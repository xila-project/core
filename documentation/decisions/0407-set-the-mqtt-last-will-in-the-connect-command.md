# 0407. Set the MQTT last will in the connect command

- Status: Accepted
- Date: 2026-12-24
- Source: Recorded ([Core #1435](https://github.com/xila-project/core/issues/1435))
- Crates: `xila-device`, `xila-network`, `xila`
- Review trigger: Several programs share one MQTT connection, or a program needs a will topic of more than 128 bytes or a will payload of more than 255 bytes.

## Context

After a power cut, the broker keeps the last retained state of a device. A
reader then shows an old value as a current one. MQTT has the last will for
this case. The client gives the will in its `CONNECT` packet, so the program
must give it before the device connects.

## Decision

The `CONNECT` command of the MQTT client device can carry a will. A flag says
that the will is present. Its quality of service and its retain flag are bits of
the connect flags. The topic and the payload follow the password, each with a
one byte length. A command without the flag has the same layout as before, so
`device::mqtt::ABI_VERSION` does not change.

The Cargo feature `mqtt_last_will` holds the support. It is off by default.
Without it, a connect command with a will fails with `Unsupported`.

The `DISCONNECT` command makes the broker discard the will. When a session with
a will ends in another way, the device closes the connection without the MQTT
`DISCONNECT` packet, and the broker publishes the will. This includes the close
of the device without a `DISCONNECT` command, which also occurs when a program
fails or is stopped.

## Alternatives that were rejected

- A control command before the connection. The device must keep the bytes of
  an opening that has no session, and the program needs one more call.
- Fields in the configuration of the device. All programs would have one will.
- The `DISCONNECT` packet on each close of the device, as without a will. The
  broker would then discard the will when a program fails.
- An expiry time in each program only. Home Assistant has this function, but
  other readers do not.

## Impact on the design priorities

Measured on 2026-12-24 with the [size probe](../../tools/size_probe/README.md)
(`--mqtt`) on `thumbv7em-none-eabihf`, Rust 1.100.0 and Clang 22.1.8.

| Build | Flash (bytes) | Static RAM (bytes) |
|---|---:|---:|
| Default features | 172484 | 140 |
| `mqtt` | 210532 | 140 |
| `mqtt_last_will` | 211268 | 140 |

The last will adds 736 bytes of flash and no static RAM. A session
keeps the will payload with the credentials until it ends. The client library
keeps room for the will topic in each session, with or without this feature.

## Consequences

A program that ends a session normally and wants readers to see that it is
away must publish that message itself before the `DISCONNECT` command.
