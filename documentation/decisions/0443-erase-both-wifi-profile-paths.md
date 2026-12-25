# 0443. Erase both Wi-Fi profile paths at a factory reset

- Status: Accepted
- Source: [Platforms #764](https://github.com/xila-project/platforms/issues/764)
- Date: 2026-12-26
- Crates: xila-authentication
- Review trigger: no supported device can hold `/configuration/system/wifi`, or a driver stores a secret in another file.

## Context

The Espressif driver stores the Wi-Fi profile, which holds the password. [Platforms decision 0106](https://github.com/xila-project/platforms/pull/795) moves it from `/configuration/system/wifi` to `/configuration/system/wifi.json`. `factory_reset` names the file that it removes ([0348](0348-factory-reset-and-password-recovery.md)). Core and Platforms change in separate pull requests.

## Decision

`factory_reset` removes `/configuration/system/wifi.json`, `/configuration/system/wifi` and `/configuration/system/.wifi-new`. `recovery::WIFI_CONFIGURATION_PATH` is the `wifi.json` path. This record changes step 3 of the order in 0348.

## Alternatives that were rejected

- Remove only `wifi.json`. A build that has this Core and an earlier driver keeps the password after a factory reset.
- Merge Core and Platforms in a fixed order. Each repository locks the other one, so an order does not protect each build.

## Impact on the design priorities

- RAM and flash memory: one more `remove_file` call and one path string. The size is not measured.
- Security: a factory reset removes the password with the earlier driver and with the new one.
- Maintainability: one temporary constant.

## Consequences

Remove the earlier path when no supported device can hold it ([#1549](https://github.com/xila-project/core/issues/1549)). The first release can do this if each build before it is a development build.
