# Core design decisions

Each decision record gives the context, decision, impact, alternatives and consequences. The source identifies a recorded choice or an inference from the code and history. Add a record for a new design choice. When a choice changes, add a record and mark the earlier record as superseded. Dates are the UTC merge date of the source pull request, the creation date of the source issue, or, for an inferred record, the date of the first commit that introduced the choice.

Numbers 0307, 0318, 0325 and 0326 are not used. Those records duplicated 0024, 0046, 0060 and 0062.

| Number                                                        | Title                                                               | Status                     | Date       |
| ------------------------------------------------------------- | ------------------------------------------------------------------- | -------------------------- | ---------- |
| [0001](0001-portable-file-system-trait.md)                    | Separate file operations from the host implementation               | Accepted                   | 2023-11-20 |
| 0002                                                          | Map early Rust tasks to host threads                                | Superseded by 0012         | 2023-12-27 |
| [0003](0003-independent-screen-contract.md)                   | Keep screen device contracts independent of LVGL                    | Accepted                   | 2024-06-06 |
| [0004](0004-task-identity.md)                                 | Associate running tasks with user and group identities              | Accepted                   | 2024-06-16 |
| [0005](0005-borrowed-paths.md)                                | Use borrowed paths for file system operations                       | Accepted                   | 2024-06-26 |
| [0006](0006-virtual-file-system.md)                           | Separate file paths from file system implementations                | Accepted                   | 2024-06-26 |
| 0007                                                          | Keep subsystem managers in process-wide singletons                  | Superseded by 0017         | 2024-07-06 |
| 0008                                                          | Use the LVGL C interface through generated Rust bindings            | Superseded by 0041         | 2024-09-23 |
| [0009](0009-file-system-policy.md)                            | Keep task and user policy above file system backends                | Accepted                   | 2024-11-28 |
| [0010](0010-task-signals.md)                                  | Accumulate cooperative task signals                                 | Accepted                   | 2025-02-10 |
| [0011](0011-no-standard-library.md)                           | Keep Core usable without the Rust standard library                  | Accepted                   | 2025-02-12 |
| [0012](0012-cooperative-task-runtime.md)                      | Run Core tasks on a cooperative async executor                      | Accepted                   | 2025-06-26 |
| [0013](0013-hashing-device.md)                                | Expose hashing as a character device                                | Accepted                   | 2025-11-30 |
| [0014](0014-portable-network-stack.md)                        | Use smoltcp for the network subsystem                               | Accepted                   | 2026-01-25 |
| [0015](0015-window-wakeup.md)                                 | Wake window consumers when events arrive                            | Accepted                   | 2026-05-13 |
| [0016](0016-window-class.md)                                  | Give windows an LVGL class and an explicit owner                    | Accepted                   | 2026-05-27 |
| [0017](0017-explicit-managers.md)                             | Pass runtime managers explicitly                                    | Accepted                   | 2026-10-09 |
| [0018](0018-core-layout.md)                                   | Classify Core crates by runtime ownership                           | Accepted                   | 2026-10-17 |
| [0019](0019-polling-input-output.md)                          | Use one polling contract for device input and output                | Accepted                   | 2026-10-19 |
| 0020                                                          | Authorize shared state through application identities               | Superseded by 0032         | 2026-10-20 |
| [0021](0021-runtime-hierarchy.md)                             | Separate executable payloads from mutable data                      | Accepted                   | 2026-10-20 |
| [0022](0022-symbolic-links.md)                                | Resolve symbolic links in the VFS namespace                         | Accepted                   | 2026-10-20 |
| [0023](0023-shutdown-control-device.md)                       | Expose system shutdown as a device command                          | Rejected                   | 2026-10-22 |
| 0024                                                          | Link only the selected font variants                                | Superseded by 0356         | 2026-10-24 |
| [0025](0025-descriptor-authority.md)                          | Bind descriptor metadata changes to the opening task                | Accepted                   | 2026-10-25 |
| [0026](0026-mount-namespace.md)                               | Protect mount points from namespace changes                         | Accepted                   | 2026-10-25 |
| [0027](0027-permission-classes.md)                            | Select one permission class for each access check                   | Accepted                   | 2026-10-25 |
| [0028](0028-wifi-control.md)                                  | Use bounded asynchronous Wi-Fi controls                             | Accepted                   | 2026-10-25 |
| [0029](0029-clock-domains.md)                                 | Separate monotonic time from adjustable UTC                         | Accepted                   | 2026-10-26 |
| 0030                                                          | Provide a reusable file picker with bounded directory pages         | Superseded by 0083         | 2026-10-26 |
| [0031](0031-virtual-cargo-workspace.md)                       | Keep the public xila facade in a dedicated crate                    | Accepted                   | 2026-10-27 |
| [0032](0032-posix-applications.md)                            | Use user and group permissions for application state                | Accepted                   | 2026-11-02 |
| [0033](0033-portable-device-mocks.md)                         | Keep reusable simulated devices in Core drivers                     | Accepted                   | 2026-11-03 |
| [0034](0034-device-layers.md)                                 | Separate device contracts from hardware traits and adapters         | Accepted                   | 2026-11-09 |
| [0035](0035-partition-tables.md)                              | Delegate partition table handling to mbrman                         | Accepted                   | 2026-11-11 |
| [0036](0036-system-lifecycle.md)                              | Separate shutdown from hardware power control                       | Accepted                   | 2026-11-13 |
| [0037](0037-task-storage.md)                                  | Reuse bounded executor task storage                                 | Accepted                   | 2026-11-12 |
| [0038](0038-bounded-window-events.md)                         | Bound window events and preserve complete input gestures            | Accepted                   | 2026-11-13 |
| [0039](0039-lvgl-heap.md)                                     | Use the system heap for LVGL by default                             | Accepted                   | 2026-11-13 |
| 0040                                                          | Encode the client owner in graphics handles                         | Superseded by 0042         | 2026-11-13 |
| [0041](0041-safe-lvgl-bindings.md)                            | Adopt typed sessions for access to LVGL                             | Accepted                   | 2026-11-13 |
| [0042](0042-lvgl-object-identity.md)                          | Use process-scoped LVGL handles                                     | Accepted                   | 2026-11-15 |
| [0043](0043-shared-sticky-directories.md)                     | Allow shared writes with sticky directory protection                | Accepted                   | 2026-11-17 |
| [0044](0044-volatile-device-mount.md)                         | Mount device nodes on a memory file system                          | Accepted                   | 2026-11-17 |
| [0045](0045-memory-capabilities.md)                           | Select memory regions by capability                                 | Accepted                   | 2026-11-18 |
| [0046](0046-portable-atomics.md)                              | Use portable atomics in runtime code                                | Accepted                   | 2026-11-18 |
| [0047](0047-in-place-resize.md)                               | Resize heap blocks in place when possible                           | Accepted                   | 2026-11-19 |
| [0048](0048-native-trust.md)                                  | Treat native code as trusted in Core                                | Accepted                   | 2026-10-25 |
| [0049](0049-recorded-home.md)                                 | Store each account's home independently of its name                 | Accepted. Partly superseded by 0456 | 2026-11-19 |
| [0050](0050-task-metrics.md)                                  | Make task activity metrics optional and portable                    | Accepted                   | 2026-11-19 |
| [0051](0051-browser-yield.md)                                 | Yield to browser tasks when a managed task yields                   | Accepted                   | 2026-11-20 |
| [0052](0052-shared-graphics-executor.md)                      | Use one generated graphics executor                                 | Accepted                   | 2026-11-20 |
| [0053](0053-unified-input-output-errors.md)                   | Use one input and output error catalog                              | Accepted                   | 2026-11-20 |
| [0054](0054-browser-time.md)                                  | Use a monotonic microsecond clock for browser timers                | Accepted                   | 2026-11-22 |
| [0055](0055-device-mount-identity.md)                         | Track open device references by mount identity                      | Accepted                   | 2026-11-22 |
| [0056](0056-directory-confinement.md)                         | Enforce directory confinement during path resolution                | Accepted                   | 2026-11-22 |
| [0057](0057-granted-task-identity.md)                         | Retain granted identity provenance through task descendants         | Accepted                   | 2026-11-22 |
| [0058](0058-log-levels.md)                                    | Use explicit log levels and an ordered filter                       | Accepted                   | 2026-11-23 |
| [0059](0059-light-rendering.md)                               | Offer a light rendering mode for slow displays                      | Accepted                   | 2026-11-24 |
| [0060](0060-data-only-device-payloads.md)                     | Require plain data for device control payloads                      | Accepted                   | 2026-11-25 |
| [0061](0061-network-time.md)                                  | Run network clock synchronization in the network subsystem          | Accepted                   | 2026-11-25 |
| [0062](0062-creation-attributes.md)                           | Pass final metadata to the backend when creating an entry           | Accepted                   | 2026-11-26 |
| [0063](0063-hardware-real-time-clock.md)                      | Keep the hardware real-time clock separate from the timer source    | Accepted                   | 2026-11-25 |
| [0064](0064-local-time-configuration.md)                      | Keep time zone policy separate from UTC clocks                      | Accepted                   | 2026-11-26 |
| [0065](0065-bluetooth-service.md)                             | Expose an optional bounded Bluetooth Low Energy service             | Accepted                   | 2026-11-27 |
| [0066](0066-executor-placement.md)                            | Make cross-executor task placement explicit                         | Accepted                   | 2026-11-27 |
| [0067](0067-graphics-session.md)                              | Require an LVGL session for access to window state                  | Accepted                   | 2026-11-27 |
| [0068](0068-retained-crash-report.md)                         | Capture crash reports without allocating                            | Accepted                   | 2026-11-27 |
| [0069](0069-compact-file-system-registries.md)                | Use sorted vectors for small file system registries                 | Accepted                   | 2026-11-28 |
| [0070](0070-d1-explicit-exports.md)                           | Expose domain modules and explicit crate-root types                 | Accepted                   | 2026-11-28 |
| [0071](0071-d2-prefixed-library-names.md)                     | Prefix Core library names with xila                                 | Accepted                   | 2026-11-28 |
| [0072](0072-d3-canonical-error-types.md)                      | Use the shared error paths and standard conversions                 | Accepted                   | 2026-11-28 |
| [0073](0073-d4-task-test-path.md)                             | Resolve the default task test path at the call site                 | Accepted                   | 2026-11-12 |
| [0074](0074-d5-device-layer-names.md)                         | Name device crates for their layer roles                            | Accepted                   | 2026-11-09 |
| [0075](0075-d6-network-device-contracts.md)                   | Place Wi-Fi and Ethernet control contracts in the device layer      | Accepted                   | 2026-10-17 |
| [0076](0076-d7-facade-boundary.md)                            | Keep internal dependencies on individual Core crates                | Accepted                   | 2026-10-27 |
| [0077](0077-d8-no-prelude.md)                                 | Keep facade imports explicit                                        | Accepted                   | 2026-10-27 |
| [0078](0078-d9-file-system-conformance.md)                    | Keep file system conformance tests in testing support               | Accepted                   | 2026-11-28 |
| [0079](0079-deepest-mount-first.md)                           | Select shutdown mounts without a sort buffer                        | Accepted                   | 2026-11-28 |
| [0080](0080-portable-hash-driver.md)                          | Give the portable hash device one owner in Core                     | Accepted                   | 2026-11-29 |
| [0081](0081-synchronous-backend-probes.md)                    | Keep synchronous VFS backend operations out of async state machines | Accepted                   | 2026-11-28 |
| [0082](0082-montserrat-single-ui-font.md)                     | Use Montserrat as the single UI font                                | Accepted                   | 2026-10-17 |
| 0083                                                          | Share one bounded file browser component                            | Superseded by 0339         | 2026-11-30 |
| 0084                                                          | Create the seeded administrator account without a password          | Superseded by 0340         | 2026-11-29 |
| [0085](0085-reserve-a-hash-for-login-disabled-accounts.md)    | Reserve a hash for accounts with login disabled                     | Accepted                   | 2026-11-30 |
| [0200](0200-native-application-portability.md)                | Build portable native applications outside the firmware             | Accepted                   | 2026-10-16 |
| [0201](0201-opaque-native-handles.md)                         | Pass typed opaque handles in the native interface                   | Accepted                   | 2026-11-12 |
| [0202](0202-startup-capabilities.md)                          | Pass launch capabilities in a size-prefixed startup block           | Accepted                   | 2026-11-12 |
| [0203](0203-suspend-blocking-native-calls.md)                 | Suspend blocking native calls on stackful coroutines                | Accepted                   | 2026-11-12 |
| [0204](0204-generate-the-application-abi.md)                  | Generate the native interface from XilaSystemTable                  | Accepted                   | 2026-11-19 |
| [0205](0205-load-static-position-independent-images.md)       | Load static position-independent images into executable memory      | Accepted                   | 2026-11-19 |
| 0206                                                          | Reject lifecycle functions in the first loader                      | Superseded by 0221         | 2026-11-19 |
| 0207                                                          | Remove the legacy public C interface and keep internal C support    | Superseded by 0365         | 2026-11-19 |
| [0208](0208-build-target-specific-posix-kits.md)              | Build target-specific SDK archives with picolibc and a POSIX layer  | Accepted                   | 2026-11-20 |
| [0209](0209-keep-c-state-per-coroutine.md)                    | Keep C library thread state in the coroutine                        | Accepted                   | 2026-11-20 |
| [0210](0210-build-rust-executables-without-std.md)            | Start native Rust support with no_std                               | Accepted                   | 2026-11-19 |
| [0211](0211-use-corosensei-for-stack-switches.md)             | Use corosensei for stack switching                                  | Accepted                   | 2026-11-21 |
| [0212](0212-own-native-resources-outside-call-frames.md)      | Keep native process resources outside suspended call frames         | Accepted                   | 2026-11-21 |
| [0213](0213-run-firmware-linked-native-programs.md)           | Run firmware-linked entries through the native process runtime      | Accepted                   | 2026-11-26 |
| [0214](0214-localize-linked-c-archives.md)                    | Localize linked C archives and serialize each program               | Accepted                   | 2026-11-26 |
| [0215](0215-track-the-current-coroutine-per-core.md)          | Track the current coroutine separately on each processor core       | Accepted                   | 2026-11-26 |
| [0216](0216-map-split-bus-xtensa-images.md)                   | Map Xtensa executable and data addresses separately                 | Accepted                   | 2026-11-26 |
| [0217](0217-select-memory-for-coroutine-stacks.md)            | Allow allocation of coroutine stacks in always-accessible memory    | Accepted                   | 2026-11-26 |
| [0218](0218-confine-native-directory-capabilities.md)         | Confine native lookups to the open directory capability             | Accepted                   | 2026-11-28 |
| [0219](0219-link-packaged-sdk-examples.md)                    | Build linked examples from the SDK archive                          | Accepted                   | 2026-11-28 |
| [0220](0220-tag-native-handle-links.md)                       | Store native handle kinds in link pointer bits                      | Accepted                   | 2026-11-28 |
| [0221](0221-run-declared-lifecycle-arrays.md)                 | Run lifecycle arrays when the native entry declares support         | Accepted                   | 2026-11-28 |
| 0222                                                          | Check RISC-V image extensions against the firmware target           | Superseded by 0335         | 2026-11-28 |
| [0223](0223-register-loaded-symbols-with-gdb.md)              | Register relocated image symbols through the GDB JIT interface      | Accepted                   | 2026-11-28 |
| [0224](0224-deny-network-access-unless-a-launch-grants-it.md) | Deny network access unless a launch grants it                       | Accepted                   | 2026-11-22 |
| [0225](0225-give-each-native-process-its-own-heap.md)         | Give each native process its own heap                               | Accepted                   | 2026-11-19 |
| [0300](0300-use-littlefs-as-block-storage-backend.md)         | Use LittleFS as the block storage backend                           | Accepted                   | 2024-09-26 |
| [0301](0301-use-external-localization-library.md)             | Use an external localization library                                | Accepted                   | 2026-07-09 |
| [0302](0302-mold-for-linux-host-linking.md)                   | Use mold for Linux host linking                                     | Accepted                   | 2026-10-02 |
| [0303](0303-compile-translations-into-the-build.md)           | Compile translations into the build                                 | Accepted                   | 2026-10-14 |
| [0304](0304-caller-owned-audio-queues.md)                     | Use caller-owned bounded audio queues                               | Accepted                   | 2026-10-17 |
| [0305](0305-mise-tasks-for-builds-and-checks.md)              | Run builds and checks through mise tasks                            | Accepted                   | 2026-10-23 |
| [0306](0306-separate-primary-and-extended-checks.md)          | Separate primary and extended checks                                | Accepted                   | 2026-10-23 |
| [0308](0308-stable-translation-identifiers.md)                | Use stable translation identifiers                                  | Accepted. Partly superseded by 0475 | 2026-10-24 |
| [0309](0309-bounded-http-response-framing.md)                 | Decode HTTP response bodies with bounded storage                    | Accepted                   | 2026-10-25 |
| [0310](0310-explicit-firmware-update-transactions.md)         | Separate firmware verification from activation                      | Accepted                   | 2026-10-26 |
| [0311](0311-vendor-littlefs-with-core-configuration.md)       | Vendor LittleFS with a default Core configuration                   | Accepted                   | 2026-10-27 |
| [0312](0312-reuse-embedded-peripheral-traits.md)              | Reuse embedded peripheral traits                                    | Accepted                   | 2026-11-04 |
| [0313](0313-backend-owned-inference-state.md)                 | Keep inference state in the backend                                 | Accepted                   | 2026-11-09 |
| [0314](0314-bound-and-redact-debug-inspection.md)             | Bound and redact debug inspection                                   | Accepted                   | 2026-11-09 |
| [0315](0315-derive-bootsplash-pose-from-time.md)              | Derive the boot splash pose from elapsed time                       | Accepted                   | 2026-11-10 |
| [0316](0316-bounded-runtime-model-loading.md)                 | Bound runtime model loading                                         | Accepted                   | 2026-11-11 |
| [0317](0317-volatile-device-file-system.md)                   | Keep device nodes in a volatile file system                         | Accepted                   | 2026-11-17 |
| [0319](0319-measure-allocations-per-test-thread.md)           | Measure test allocations per thread                                 | Accepted                   | 2026-11-19 |
| [0320](0320-delete-bootsplash-under-graphics-lock.md)         | Delete the boot splash under the graphics lock                      | Accepted                   | 2026-11-19 |
| [0321](0321-isolate-low-level-test-support.md)                | Separate test support from the full runtime                         | Accepted                   | 2026-11-19 |
| [0322](0322-derive-core-compatibility-from-version.md)        | Derive Core compatibility from the Xila version                     | Accepted                   | 2026-11-21 |
| [0323](0323-bound-package-download-retries.md)                | Bound package download retries on hosted runners                    | Accepted                   | 2026-11-21 |
| [0324](0324-convert-civil-time-with-posix-rules.md)           | Convert civil time with compact time zone rules                     | Accepted                   | 2026-11-25 |
| [0327](0327-serialize-account-changes.md)                     | Serialize persistent account changes                                | Accepted                   | 2026-11-27 |
| [0328](0328-reload-littlefs-after-rename-failure.md)          | Reload LittleFS after a failed rename                               | Accepted                   | 2026-11-27 |
| 0329                                                          | Restrict the LittleFS string stub to bare metal                     | Superseded by 0366         | 2026-11-28 |
| [0330](0330-inherit-core-workspace-lints.md)                  | Inherit Core's workspace lint levels                                | Accepted                   | 2026-11-28 |
| [0331](0331-reject-full-httparse-replacement.md)              | Reject the full httparse parser replacement                         | Rejected                   | 2026-11-29 |
| [0332](0332-firmware-update-trust-boundary.md)                | Keep trust material out of the firmware update API                  | Accepted                   | 2026-10-26 |
| [0333](0333-version-bumps-in-release-pull-requests.md)        | Bump the Xila version only in release pull requests                 | Accepted                   | 2026-11-22 |
| [0334](0334-no-crates-io-before-the-first-release.md)         | Keep Core crates off crates.io before the first release             | Accepted                   | 2026-11-22 |
| [0335](0335-require-risc-v-architecture-attributes.md)        | Require RISC-V architecture attributes                              | Accepted                   | 2026-11-29 |
| [0336](0336-require-xtensa-configuration-notes.md)            | Require Xtensa configuration notes                                  | Accepted                   | 2026-11-30 |
| [0337](0337-fuzz-untrusted-parsers.md)                        | Fuzz the parsers that read untrusted data in a separate workspace   | Accepted                   | 2026-11-30 |
| [0338](0338-verified-tls-service.md)                          | Verify TLS in the network service                                   | Proposed                   | 2026-11-29 |
| [0339](0339-file-browser-list-and-grid.md)                  | Add a bounded grid view to the shared file browser                 | Accepted                   | 2026-12-01 |
| [0340](0340-create-first-account-at-login.md)                 | Create the first account at login                                  | Accepted. Partly superseded by 0456 | 2026-12-01 |
| [0341](0341-scroll-under-the-pointer.md)                     | Scroll under the pointer                                           | Accepted                   | 2026-12-01 |
| [0342](0342-model-task-synchronization-on-the-host.md)        | Model task synchronization on the host                              | Accepted                   | 2026-12-02 |
| [0343](0343-shared-modal-dialog.md)                          | Provide a shared modal dialog                                       | Accepted                   | 2026-12-02 |
| [0344](0344-link-a-core-size-probe.md)                       | Link a Cortex-M probe to check Core size                            | Accepted                   | 2026-12-02 |
| [0345](0345-stable-graphics-interface.md)                   | Freeze the graphics call interface                                  | Accepted                   | 2026-12-02 |
| [0346](0346-account-management-operations.md)                | Manage accounts and groups as root                                  | Accepted. Partly superseded by 0456 | 2026-12-06 |
| [0347](0347-transfer-files-over-the-console.md)               | Transfer files over the console                                     | Accepted                   | 2026-12-06 |
| [0348](0348-factory-reset-and-password-recovery.md)          | Factory reset and recovery of a lost password                       | Accepted. Partly superseded by 0456 | 2026-12-06 |
| [0349](0349-write-a-minimal-multicast-dns-responder.md)      | Write a minimal multicast DNS responder                             | Accepted                   | 2026-12-06 |
| [0350](0350-power-management.md)                              | Select sleep states in the executor idle path with sleep locks      | Accepted                   | 2026-12-18 |
| [0351](0351-supervise-executors-with-a-hardware-watchdog.md)  | Supervise the executors with a hardware watchdog                   | Accepted                   | 2026-12-06 |
| [0352](0352-synchronous-path-resolution.md)                 | Resolve paths and check permissions in plain functions              | Accepted                   | 2026-12-07 |
| [0353](0353-dim-and-turn-off-the-idle-screen.md)              | Dim and turn off the screen backlight when idle                     | Accepted                   | 2026-12-06 |
| [0354](0354-synchronous-task-and-account-tables.md)          | Keep the task and account tables in sorted vectors behind a synchronous lock | Accepted          | 2026-12-07 |
| [0356](0356-alphabet-glyph-sets.md)                          | Build the fonts for the alphabets of the board                     | Accepted                   | 2026-12-07 |
| [0357](0357-wait-for-window-event-and-signal-wakeup.md)        | Wait for window events and wake tasks on signals                    | Accepted                   | 2026-12-07 |
| [0358](0358-optional-graphics-diagnostics.md)               | Make graphics diagnostics optional                                  | Accepted                   | 2026-12-07 |
| [0359](0359-serialize-storage-formatting.md)                | Serialize storage formatting with device and mount operations       | Accepted                   | 2026-11-30 |
| [0360](0360-yield-during-file-system-operations.md)         | Yield to the executor during long file system operations            | Accepted                   | 2026-12-08 |
| [0361](0361-derive-account-passwords-with-pbkdf2.md)       | Derive account passwords with PBKDF2                                | Accepted                   | 2026-12-08 |
| [0362](0362-share-the-file-open-poll-function.md)           | Share the file open poll function                                  | Accepted                   | 2026-12-08 |
| [0363](0363-format-unsigned-units-with-integers.md)           | Format unsigned units with integers                                | Accepted                   | 2026-12-08 |
| [0364](0364-reserve-memory-for-lvgl-and-report-assertions.md) | Keep a memory reserve for LVGL and report its assertions            | Accepted                   | 2026-12-12 |
| [0365](0365-export-a-weak-c-formatter-from-c-support.md)   | Export a weak C formatter from `c_support`                          | Accepted                   | 2026-12-12 |
| [0366](0366-provide-c-library-names-from-c-support.md)      | Provide the C library names from `c_support` on targets without a C library | Accepted                   | 2026-12-12 |
| [0367](0367-store-utc-as-seconds-and-nanoseconds.md)       | Store UTC as seconds and nanoseconds and read file timestamps in seconds | Accepted                   | 2026-12-12 |
| [0368](0368-launch-an-executable-with-one-future.md)         | Launch an executable with one future                               | Accepted                   | 2026-12-12 |
| [0369](0369-rename-the-function-table-to-xilasystemtable.md) | Rename the application function table to XilaSystemTable             | Accepted                   | 2026-12-12 |
| [0370](0370-share-the-console-protocol.md)                   | Share the console protocol                                         | Accepted                   | 2026-12-12 |
| [0371](0371-select-software-renderer-formats.md)             | Link only the software renderer formats that Xila draws            | Accepted                   | 2026-12-13 |
| [0372](0372-capture-the-display-in-bands.md)                  | Capture the display in bands                                        | Accepted                   | 2026-12-13 |
| [0373](0373-hold-model-states-in-the-loader.md)               | Hold model states in the loader                                     | Accepted                   | 2026-12-14 |
| [0374](0374-use-polling-for-uart-device-nodes.md)             | Use polling for UART device nodes                                   | Accepted                   | 2026-12-15 |
| [0375](0375-add-an-mqtt-client-device.md)                      | Add an MQTT client device                                           | Accepted                   | 2026-12-16 |
| [0376](0376-define-an-i2s-stream-contract.md)                 | Define an I2S stream contract that lends DMA buffers                | Accepted                   | 2026-12-15 |
| [0377](0377-share-usb-device-class-registration.md) | Share USB device class registration | Accepted | 2026-12-15 |
| [0378](0378-release-a-gpio-line-with-its-last-descriptor.md) | Release a GPIO line with its last descriptor | Accepted | 2026-12-18 |
| [0379](0379-read-gpio-edge-events-from-the-line-node.md) | Read GPIO edge events from the line node | Accepted | 2026-12-18 |
| [0380](0380-keep-recent-log-lines-in-a-text-ring.md) | Keep recent log lines in a text ring | Accepted | 2026-12-18 |
| [0381](0381-start-packaged-services-from-one-file-each.md) | Start packaged services from one file each | Accepted | 2026-12-18 |
| [0382](0382-check-the-owner-before-signaling-a-task.md) | Check the owner before signaling a task | Accepted | 2026-12-18 |
| [0383](0383-bounded-analog-reads.md) | Bound analog reads | Accepted | 2026-12-15 |
| [0384](0384-report-pulse-width-controls.md) | Report pulse-width controls | Accepted | 2026-12-19 |
| [0388](0388-sample-heap-fragmentation-on-request.md) | Sample heap fragmentation on request | Accepted | 2026-12-20 |
| [0389](0389-read-one-sensor-quantity.md) | Read one sensor quantity at a time | Accepted | 2026-12-18 |
| [0390](0390-wait-for-the-littlefs-mount-in-close.md) | Wait for the LittleFS mount in a close | Accepted | 2026-12-22 |
| [0392](0392-keep-one-copy-of-shared-asynchronous-code.md) | Keep one copy of shared asynchronous code | Accepted | 2026-12-22 |
| [0393](0393-scale-the-interface-with-the-screen-density.md) | Scale the interface with the screen density | Accepted | 2026-12-23 |
| [0394](0394-select-the-on-screen-keyboard-layout.md) | Select the layout of the on-screen keyboard | Accepted | 2026-12-23 |
| [0395](0395-keep-the-posix-current-directory-as-a-path.md) | Keep the POSIX current directory as an unresolved path | Accepted | 2026-12-23 |
| [0396](0396-bind-terminal-interrupts-to-task-registrations.md) | Bind terminal interrupts to task registrations | Accepted | 2026-12-23 |
| [0398](0398-share-immutable-native-libraries.md) | Share immutable native libraries | Accepted | 2026-12-24 |
| [0399](0399-add-a-tcp-client-device.md) | Add a TCP client device | Accepted | 2026-12-24 |
| [0400](0400-store-immutable-images.md) | Store immutable images outside LittleFS | Accepted | 2026-12-24 |
| [0401](0401-run-native-images-from-the-code-store.md) | Run native images from the code store | Accepted | 2026-12-24 |
| [0403](0403-bound-http-server-framing.md) | Bound HTTP server request heads and responses | Accepted | 2026-12-24 |
| [0404](0404-free-the-entry-of-a-removed-device.md) | Free the entry of a removed device node | Accepted | 2026-12-24 |
| [0405](0405-size-the-on-screen-keyboard-by-density.md) | Size the on-screen keyboard by the screen density | Accepted | 2026-12-24 |
| [0406](0406-restart-an-always-service-without-a-limit.md) | Restart an always service without a limit | Accepted | 2026-12-24 |
| [0407](0407-set-the-mqtt-last-will-in-the-connect-command.md) | Set the MQTT last will in the connect command | Accepted | 2026-12-24 |
| [0408](0408-make-account-records-without-a-kernel.md) | Make account records without a running kernel | Accepted. Partly superseded by 0456 | 2026-12-24 |
| [0409](0409-start-installed-native-programs.md) | Start the native programs of installed packages | Accepted | 2026-12-24 |
| [0410](0410-run-each-packaged-service-as-its-own-user.md) | Run each packaged service as its own user | Accepted | 2026-12-24 |
| [0411](0411-give-the-startup-accessor-a-fixed-address.md) | Give the startup accessor a fixed address | Accepted | 2026-12-24 |
| [0412](0412-store-one-payload-in-a-window-event.md) | Store one payload in a window event | Accepted | 2026-12-24 |
| [0413](0413-keep-user-data-at-an-executable-path.md) | Keep user data at an executable path | Accepted | 2026-12-25 |
| [0416](0416-free-the-start-state-of-a-program-when-it-runs.md) | Free the start state of a program when it runs | Accepted | 2026-12-25 |
| [0417](0417-resolve-local-names-with-a-one-shot-query.md) | Resolve `.local` names with a one-shot multicast DNS query | Accepted | 2026-12-25 |
| [0418](0418-report-the-size-and-free-space-of-a-volume.md) | Report the size and the free space of a volume | Accepted | 2026-12-25 |
| [0419](0419-stop-a-sensor-after-the-last-close.md) | Stop a sensor after the last close | Accepted | 2026-12-25 |
| [0420](0420-announce-services-with-dns-sd.md) | Announce services with DNS-SD in the multicast DNS responder | Accepted | 2026-12-25 |
| [0421](0421-store-network-configuration.md) | Store the address configuration of an interface in Core | Accepted | 2026-12-25 |
| [0422](0422-limit-address-requests-for-each-host.md) | Limit address requests for each host | Accepted | 2026-12-25 |
| [0423](0423-give-a-result-for-each-mqtt-command.md) | Give a result for each MQTT command | Accepted | 2026-12-25 |
| [0424](0424-relocate-native-images-during-installation.md) | Relocate native images during installation | Proposed | 2026-12-25 |
| [0425](0425-keep-option-parser-state-in-each-native-process.md) | Keep option parser state in each native process | Accepted | 2026-12-25 |
| [0426](0426-validate-pull-requests-in-a-merge-queue.md) | Validate pull requests in a merge queue | Accepted | 2026-12-25 |
| [0427](0427-start-installed-programs-from-store-records.md) | Start installed programs from store records | Proposed | 2026-12-25 |
| 0428 | Give a loaded native program the home of its user by default | Superseded by 0432 | 2026-12-25 |
| [0429](0429-refuse-the-network-devices-to-services-without-the-right.md) | Refuse the network devices to services without the right | Accepted | 2026-12-25 |
| [0430](0430-identify-the-mount-in-file-statistics.md) | Identify the mount of an entry in the file statistics | Accepted | 2026-12-25 |
| [0431](0431-keep-cryptography-crates-without-a-wrapper-library.md) | Keep the cryptography crates without a wrapper library | Accepted | 2026-12-25 |
| [0432](0432-give-a-native-program-the-root-of-the-system.md) | Give a native program the root directory of the system | Accepted | 2026-12-26 |
| [0433](0433-change-password-in-one-operation.md) | Check the current password and set the new one in one operation | Accepted | 2026-12-25 |
| [0434](0434-keep-the-synchronous-adapters-outside-of-the-operation-traits.md) | Keep the synchronous adapters outside of the operation traits | Accepted | 2026-12-26 |
| [0435](0435-negotiate-console-protocol-version-and-tag-digests.md) | Negotiate the console protocol version range and tag digests | Accepted | 2026-12-26 |
| [0438](0438-version-the-stored-records.md) | Version the file attributes and the code store records | Accepted | 2026-12-26 |
| [0439](0439-give-each-little-fs-entry-a-persistent-inode.md) | Give each LittleFS entry a persistent inode | Accepted | 2026-12-26 |
| [0440](0440-let-the-structures-of-the-native-interface-grow.md) | Let the structures of the native interface grow | Accepted | 2026-12-26 |
| [0441](0441-check-the-minor-version-only-in-the-host.md) | Check the minor version of a loaded program only in the host | Accepted | 2026-12-26 |
| [0442](0442-load-libraries-through-a-typed-structure.md) | Load shared libraries through a typed structure | Accepted | 2026-12-26 |
| [0443](0443-erase-the-versioned-wifi-profile.md) | Erase the versioned Wi-Fi profile at a factory reset | Accepted | 2026-12-26 |
| [0444](0444-send-packaged-service-output-to-the-log.md) | Send packaged service output to the log | Accepted | 2026-12-26 |
| [0445](0445-open-the-first-installation-from-the-stored-records.md) | Open the first installation from the stored records | Accepted. Partly superseded by 0456 | 2026-12-26 |
| [0447](0447-give-a-device-the-program-that-opens-it.md) | Give a device the program that opens it | Accepted | 2026-12-26 |
| [0448](0448-keep-a-lower-limit-of-the-time-from-certificates.md) | Keep a lower limit of the time from verified certificates | Accepted | 2026-12-26 |
| [0449](0449-limit-multicast-dns-answers-for-each-record.md) | Limit multicast DNS answers for each record | Accepted | 2026-12-26 |
| [0450](0450-answer-negatively-for-a-missing-ipv6-address.md) | Answer negatively for a missing IPv6 address | Accepted | 2026-12-26 |
| [0451](0451-scan-for-free-blocks-in-steps.md) | Scan for free blocks in steps | Accepted | 2026-12-26 |
| [0452](0452-yield-during-the-password-derivation.md) | Yield during the password derivation | Accepted | 2026-12-26 |
| [0453](0453-add-led-strip-device-class.md) | Add an addressable LED strip device class | Accepted | 2026-12-26 |
| [0454](0454-let-a-native-program-declare-its-stack-size.md) | Let a native program declare its stack size | Accepted | 2026-12-26 |
| [0455](0455-limit-an-incomplete-tcp-handshake.md) | Limit the time of an incomplete TCP handshake | Accepted | 2026-12-26 |
| [0456](0456-save-persistent-data-completely-or-not-at-all.md) | Save persistent data completely or not at all | Accepted | 2026-12-26 |
| [0457](0457-limit-the-processor-time-of-one-poll-in-the-tests.md) | Limit the processor time of one poll in the tests | Accepted | 2026-12-26 |
| [0458](0458-adapt-chip-drivers-to-the-sensor-class.md) | Adapt chip drivers to the sensor class | Accepted | 2026-12-26 |
| [0459](0459-let-typed-characters-give-up-their-slot.md) | Let typed characters give up their slot in the window queue | Accepted | 2026-12-26 |
| [0460](0460-check-the-right-in-the-operation.md) | Check the right in the operation | Accepted | 2026-12-26 |
| [0461](0461-continue-the-shutdown-after-the-limit-of-a-stage.md) | Continue the shutdown after the limit of a stage | Accepted | 2026-12-27 |
| [0462](0462-refuse-unknown-program-notes.md) | Refuse unknown program notes | Accepted | 2026-12-27 |
| [0464](0464-limit-a-silent-tcp-connection.md) | Limit a silent TCP connection | Accepted | 2026-12-27 |
| [0465](0465-give-the-opening-to-the-readiness-probe.md) | Give the opening to the readiness probe | Accepted | 2026-12-27 |
| [0467](0467-limit-coroutine-stacks-with-the-processor-register.md) | Limit coroutine stacks with the stack limit register | Accepted | 2026-12-27 |
| [0468](0468-keep-the-line-discipline-of-a-terminal-in-core.md) | Keep the line discipline of a terminal in Core | Accepted | 2026-12-27 |
| [0469](0469-identify-a-board-and-sign-in-with-frames.md) | Identify a board and sign in with frames | Accepted | 2026-12-28 |
| [0470](0470-give-the-storage-one-format-number.md) | Give the storage one format number | Accepted | 2026-12-28 |
| [0471](0471-let-the-class-choose-the-access-to-its-nodes.md) | Let the class choose the access to its nodes | Accepted | 2026-12-29 |
| [0472](0472-return-the-shared-error-kind-from-peripheral-drivers.md) | Return the shared error kind from peripheral drivers | Accepted | 2026-12-29 |
| [0473](0473-keep-only-replaced-operations-in-the-device-traits.md) | Keep only the operations that a device replaces in the device traits | Accepted | 2026-12-29 |
| [0474](0474-follow-the-standard-path-rules.md) | Follow the rules of the standard path type | Accepted | 2026-12-29 |
| [0475](0475-check-the-catalogs-with-the-library-command.md) | Check the catalogs with the command of the localization library | Accepted | 2026-12-30 |
| [0476](0476-keep-directory-entry-operations-for-host-file-systems-only.md) | Keep directory entry operations for host file systems only | Accepted | 2026-12-30 |
| [0477](0477-compact-long-directory-logs-at-the-mount.md) | Compact long directory logs at the mount | Accepted | 2026-12-30 |
