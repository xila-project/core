# 0443. Erase the versioned Wi-Fi profile at a factory reset

- Status: Accepted
- Source: [Platforms #764](https://github.com/xila-project/platforms/issues/764)
- Date: 2026-12-26
- Crates: xila-authentication
- Review trigger: a driver stores a secret in another file, or a released device holds `/configuration/system/wifi`.

## Context

The Espressif driver stores the Wi-Fi profile, which holds the password. [Platforms decision 0106](https://github.com/xila-project/platforms/pull/795) moves it from `/configuration/system/wifi` to `/configuration/system/wifi.json`. `factory_reset` names the file that it removes ([0348](0348-factory-reset-and-password-recovery.md)). Xila has no release.

## Decision

`factory_reset` removes `/configuration/system/wifi.json` and `/configuration/system/.wifi-new`. It does not remove the earlier `/configuration/system/wifi`. `recovery::WIFI_CONFIGURATION_PATH` is the `wifi.json` path. This record changes step 3 of the order in 0348.

## Alternatives that were rejected

- Remove the earlier path too. Each firmware would hold code for a file that only development builds wrote.

## Impact on the design priorities

- RAM and flash memory: no change.
- Security: on a board that ran an earlier development build, the earlier file keeps the password until the storage image is written again.

## Consequences

A board with an earlier build needs a new storage image. Platforms takes this Core and the driver of 0106 in the same pull request. With one change only, a factory reset keeps the password.
