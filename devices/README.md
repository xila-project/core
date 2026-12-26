# Device contracts

`devices/` (`xila-device`, imported as `device`) defines the application-visible VFS device class contracts: control command kind bytes, command identifiers (`file_system::define_command!`), and versioned `#[repr(C)]` ABI payload and configuration structures passed through `File::control`.

Wi-Fi is the contract of a network device: `device::wifi` holds its command identifiers, payload types and validation. The network stack in [`subsystems/network`](../subsystems/network/README.md) does not own or re-export it. Drivers and callers import it from this crate. The generic network interface controls (addresses, routes, link state) stay in `network` because their payloads are types of the running stack.

It is a dependency-light contract crate that depends only on `file_system` (and small pure crates when strictly needed), never on runtime subsystems, the VFS implementation, or hardware drivers.

Platform-independent VFS device adapters live in [drivers](../drivers/README.md) (see the layer model there), hardware-facing controller traits live in [libraries](../libraries/README.md) (such as `peripherals`), and runtime-owned services live in [subsystems](../subsystems/README.md).

`device::tcp_client` holds the `CONNECT` command of the TCP client device and the `b't'` command kind.

The optional `usb-device` feature exposes the read-only status command for nodes under `/devices/usb`. Enable `usb-device` in `xila-drivers-peripherals` to mount the nodes. This also enables the controller and class registration contracts in `xila-peripherals`. A platform registers classes before it starts the USB device. Each class can expose a separate interface to applications.

The optional `i2s` feature exposes the I2S stream commands (`device::i2s`) and the `b'I'` command kind. Enable `i2s` in `xila-drivers-peripherals` to mount I2S nodes under `/devices/i2s`.

The optional `led-strip` feature exposes the addressable LED strip commands (`device::led_strip`) and the `b'R'` kind. See [addressable LED strips](../drivers/peripherals/README.md#addressable-led-strips) for the pixel format and brightness limit.

The optional `sensor` feature exposes the sensor commands and the `b'S'` kind.
See [sensor nodes](../drivers/peripherals/README.md#sensors) for the units and sampling limits.

## Design decisions

- [0003. Keep screen device contracts independent of LVGL](../documentation/decisions/0003-independent-screen-contract.md)
- [0013. Expose hashing as a character device](../documentation/decisions/0013-hashing-device.md)
- [0023. Expose system shutdown as a device command](../documentation/decisions/0023-shutdown-control-device.md)
- [0034. Separate device contracts from hardware traits and adapters](../documentation/decisions/0034-device-layers.md)
- [0036. Separate shutdown from hardware power control](../documentation/decisions/0036-system-lifecycle.md)
- [0060. Require plain data for device control payloads](../documentation/decisions/0060-data-only-device-payloads.md)
- [0063. Keep the hardware real-time clock separate from the timer source](../documentation/decisions/0063-hardware-real-time-clock.md)
- [0065. Expose an optional bounded Bluetooth Low Energy service](../documentation/decisions/0065-bluetooth-service.md)
- [0074. Name device crates for their layer roles](../documentation/decisions/0074-d5-device-layer-names.md)
- [0075. Place Wi-Fi and Ethernet control contracts in the device layer](../documentation/decisions/0075-d6-network-device-contracts.md)
- [0080. Give the portable hash device one owner in Core](../documentation/decisions/0080-portable-hash-driver.md)
- [0351. Supervise the executors with a hardware watchdog](../documentation/decisions/0351-supervise-executors-with-a-hardware-watchdog.md)
- [0375. Add an MQTT client device](../documentation/decisions/0375-add-an-mqtt-client-device.md)
- [0376. Define an I2S stream contract that lends DMA buffers](../documentation/decisions/0376-define-an-i2s-stream-contract.md)
- [0389. Read one sensor quantity at a time](../documentation/decisions/0389-read-one-sensor-quantity.md)
- [0399. Add a TCP client device](../documentation/decisions/0399-add-a-tcp-client-device.md)
- [0407. Set the MQTT last will in the connect command](../documentation/decisions/0407-set-the-mqtt-last-will-in-the-connect-command.md)
- [0453. Add an addressable LED strip device class](../documentation/decisions/0453-add-led-strip-device-class.md)
