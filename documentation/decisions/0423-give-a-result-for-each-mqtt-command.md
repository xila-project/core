# 0423. Give a result for each MQTT command

- Status: Accepted
- Date: 2026-12-25
- Source: Recorded ([Core #1276](https://github.com/xila-project/core/issues/1276))
- Crates: `xila-device`, `xila-network`
- Review trigger: a program must know which command the broker refused, or must keep the session after a refusal. Or `minimq` lets the caller set the first packet identifier.

## Context

The MQTT client device of [0375](0375-add-an-mqtt-client-device.md) accepts a command and gives no result. A program that publishes a measurement cannot know that the broker has it. It can then delete the value too early, or enter a sleep state before the value left.

The client library knows the state of each packet: it keeps the packet until the broker acknowledges it.

## Decision

The subscribe, unsubscribe and publish commands start with an identifier of two bytes. The application selects it. The device returns it in the new event `COMPLETED` when the broker acknowledged the command. This is `SUBACK`, `UNSUBACK`, `PUBACK` for QoS 1 and `PUBCOMP` for QoS 2. A QoS 0 publication has no acknowledgement, so its event tells only that the client sent it.

The identifier zero asks for no event. A program that does not need the results then reads no more events than before.

The session keeps the identifier and the packet handle in a table with eight entries. The client library waits for at most eight acknowledgements, so the table cannot become full.

A refusal has no event of its own. The client library removes the packet, then returns an error that does not name it. One step can also process several acknowledgements. Thus the device cannot always know which command the broker refused. It ends the session with `ProtocolError`, as before, and never reports a refused command as completed. After `DISCONNECTED`, each command without a `COMPLETED` event has an unknown state.

An MQTT 3.1.1 session without a clean session has no QoS 2 publications: `write` returns `Unsupported`, and the session continues. Only such a session can be resumed. The rule also applies when the broker did not resume it, so that a developer sees the error in the first test and not after a lost connection. The broker keeps the packet identifiers of unfinished QoS 2 publications, but `minimq` 0.13 starts at 1 again for each opening. The broker can then take a new message for an old one, discard it and acknowledge it (MQTT 3.1.1, section 4.3.3). The result would be false. QoS 1 has no such problem, because the broker does not compare its identifiers.

`device::mqtt::ABI_VERSION` stays 1, although the layout changes. No version of Xila is released, so no program with the old layout must be refused. Firmware and programs must use the same revision of `xila-device`.

## Alternatives that were rejected

- **An event for each publication in the order of the commands, without an identifier.** The frames do not change, but a broker can acknowledge a subscription and a publication in another order, and a program that reads no results gets more events.
- **`write` waits for the acknowledgement.** The result needs no event, but only one command can wait at a time, and each publication then takes one round trip to the broker.
- **An event with an error code for a refused command.** The device can find the command only when no other command was acknowledged in the same step. A result that depends on the arrival time of packets is worse than none.
- **Start the packet identifiers after the last one, or at a random value.** `minimq` has no public function for this. A random value would also only make the false result rare, and the last value is lost when the device restarts.
- **Refuse QoS 2 only after the broker resumed the session.** The device knows this after it accepted the command, so it could only end the session. The error would also be rare and appear late.
- **Only document the QoS 2 case.** The program would believe a result that is false. An error is safer.
- **A new Cargo feature for the results.** It would make two frame layouts, for a small saving.

## Impact on the design priorities

The size probe (`thumbv7em-none-eabihf`, `release-embedded`, 25 December 2026) with the feature `mqtt`:

| Build | Flash (bytes) | Static RAM (bytes) |
|---|---:|---:|
| Before | 213,304 | 140 |
| With the results | 214,592 | 140 |
| Difference | +1,288 | 0 |

A session needs 128 bytes more of heap memory for the table (calculated for a 32-bit target). Each event is one allocation of five bytes, and at most three events exist at a time, as before.

## Consequences

- A program that asks for results must read its events. When it does not, the session waits and takes no more commands.
- The largest payload of a publication is two bytes smaller for the same transmit buffer.
- The guest library and the `mqtt` command of Applications must write the new layout when they update Core.
