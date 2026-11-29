# Architecture decision records

Read these records to understand design choices in Core. Use one record per decision and number the records in date order. Mark the source as recorded or inferred. When a choice changes, add a record and mark the earlier record as superseded.

| Number | Title                                                                                                  | Status   | Date       |
| ------ | ------------------------------------------------------------------------------------------------------ | -------- | ---------- |
| 0300   | [Use LittleFS as the block storage backend](0300-use-littlefs-as-block-storage-backend.md)             | Accepted | 2024-09-26 |
| 0301   | [Use an external localization library](0301-use-external-localization-library.md)                      | Accepted | 2026-07-09 |
| 0302   | [Use mold for Linux host linking](0302-mold-for-linux-host-linking.md)                                 | Accepted | 2026-10-02 |
| 0303   | [Compile translations into the build](0303-compile-translations-into-the-build.md)                     | Accepted | 2026-10-14 |
| 0304   | [Use caller-owned bounded audio queues](0304-caller-owned-audio-queues.md)                             | Accepted | 2026-10-17 |
| 0305   | [Run builds and checks through mise tasks](0305-mise-tasks-for-builds-and-checks.md)                   | Accepted | 2026-10-23 |
| 0306   | [Separate primary and extended checks](0306-separate-primary-and-extended-checks.md)                   | Accepted | 2026-10-23 |
| 0307   | [Link only the selected font objects](0307-link-only-selected-font-objects.md)                         | Accepted | 2026-10-24 |
| 0308   | [Use stable translation identifiers](0308-stable-translation-identifiers.md)                           | Accepted | 2026-10-24 |
| 0309   | [Decode HTTP response bodies with bounded storage](0309-bounded-http-response-framing.md)              | Accepted | 2026-10-25 |
| 0310   | [Separate firmware verification from activation](0310-explicit-firmware-update-transactions.md)        | Accepted | 2026-10-26 |
| 0311   | [Vendor LittleFS with a default Core configuration](0311-vendor-littlefs-with-core-configuration.md)   | Accepted | 2026-10-27 |
| 0312   | [Reuse embedded peripheral traits](0312-reuse-embedded-peripheral-traits.md)                           | Accepted | 2026-11-04 |
| 0313   | [Keep inference state in the backend](0313-backend-owned-inference-state.md)                           | Accepted | 2026-11-09 |
| 0314   | [Bound and redact debug inspection](0314-bound-and-redact-debug-inspection.md)                         | Accepted | 2026-11-09 |
| 0315   | [Derive the boot splash pose from elapsed time](0315-derive-bootsplash-pose-from-time.md)              | Accepted | 2026-11-10 |
| 0316   | [Bound runtime model loading](0316-bounded-runtime-model-loading.md)                                   | Accepted | 2026-11-11 |
| 0317   | [Keep device nodes in a volatile file system](0317-volatile-device-file-system.md)                     | Accepted | 2026-11-17 |
| 0318   | [Let the platform select the atomic backend](0318-platform-selects-atomic-backend.md)                  | Accepted | 2026-11-18 |
| 0319   | [Measure test allocations per thread](0319-measure-allocations-per-test-thread.md)                     | Accepted | 2026-11-19 |
| 0320   | [Delete the boot splash under the graphics lock](0320-delete-bootsplash-under-graphics-lock.md)        | Accepted | 2026-11-19 |
| 0321   | [Separate test support from the full runtime](0321-isolate-low-level-test-support.md)                  | Accepted | 2026-11-19 |
| 0322   | [Derive Core compatibility from the Xila version](0322-derive-core-compatibility-from-version.md)      | Accepted | 2026-11-21 |
| 0323   | [Bound package download retries on hosted runners](0323-bound-package-download-retries.md)             | Accepted | 2026-11-21 |
| 0324   | [Convert civil time with compact time zone rules](0324-convert-civil-time-with-posix-rules.md)         | Accepted | 2026-11-25 |
| 0325   | [Require plain data for control payloads](0325-require-plain-control-payloads.md)                      | Accepted | 2026-11-25 |
| 0326   | [Commit LittleFS file attributes with data](0326-commit-littlefs-attributes-with-data.md)              | Accepted | 2026-11-26 |
| 0327   | [Serialize persistent account changes](0327-serialize-account-changes.md)                              | Accepted | 2026-11-27 |
| 0328   | [Reload LittleFS after a failed rename](0328-reload-littlefs-after-rename-failure.md)                  | Accepted | 2026-11-27 |
| 0329   | [Restrict the LittleFS string stub to bare metal](0329-restrict-littlefs-string-stub-to-bare-metal.md) | Accepted | 2026-11-28 |
| 0330   | [Inherit Core's workspace lint levels](0330-inherit-core-workspace-lints.md)                           | Accepted | 2026-11-28 |
| 0331   | [Reject the full httparse parser replacement](0331-reject-full-httparse-replacement.md)                | Rejected | 2026-11-29 |
