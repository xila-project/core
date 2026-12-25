# Fuzzing the parsers that read untrusted data

This directory holds the cargo-fuzz harnesses for every Core parser that reads
data from outside the device or from a Wasm guest. See
<https://github.com/xila-project/core/issues/904> and
[decision 0337](../documentation/decisions/0337-fuzz-untrusted-parsers.md).

The harnesses live in their own Cargo workspace on purpose. Only the fuzz job
builds them, with the pinned nightly compiler that libFuzzer and
AddressSanitizer need. The Core crates keep Rust 1.100 as their MSRV, and
firmware builds do not change. A crate that keeps a parser private exposes it
to the harnesses through a `fuzzing` Cargo feature, which no firmware build
enables.

## Run locally

```sh
mise run fuzz:run                          # every target for 120 seconds each
FUZZ_SECONDS=15 FUZZ_JOBS=4 mise run fuzz:run     # the pull request run
FUZZ_TARGET=native_loader FUZZ_SECONDS=1800 mise run fuzz:run
FUZZ_JOBS=4 mise run fuzz:run              # 4 parallel workers per target
FUZZ_GROUP=0 FUZZ_GROUPS=5 mise run fuzz:run  # every fifth target, from the first
FUZZ_BUILD_ONLY=1 mise run fuzz:run        # build the targets, do not run them
mise run fuzz:seeds                        # write fuzz/seeds/ again
```

A target that fails does not stop the other targets. The task fails at the end and
names the targets that failed.

The `graphics_call` target builds LVGL and its fonts: run `mise run deps:npm`
first. The task needs `clang`, as the Core host build does.

Corpora, build output and crash files stay in `fuzz/corpus`, `fuzz/target` and
`fuzz/artifacts`, which Git ignores. Set `CARGO_TARGET_DIR` and `FUZZ_CORPUS`
to keep them outside the repository. To reproduce a crash, run the target on
the crash file: `cargo fuzz run <target> fuzz/artifacts/<target>/<file>`.

## Continuous integration

The `Fuzz` workflow runs the targets at two times:

| Event | Jobs | Time for each target |
| --- | --- | --- |
| Pull request that changes Core code | one job | 15 seconds |
| Every night at 00:10 UTC | the pull request job, then five jobs | 15 seconds, then 600 seconds |

A short run finds a shallow bug. A bug that a target needs more than 15 seconds
to find appears in the next night run, not in the pull request. The night run
tests `main`, so it can report the bug after the merge. To test a change to a
parser for longer before the merge, run the target locally or start the
workflow by hand on the branch.

Each night job takes every fifth file of `fuzz_targets/`, so a new target needs
no change to the workflow. A policy test checks that the groups cover every
target and that the job time limit still covers the largest group.

A pull request can read only the caches that `main` saved. The cache key comes
from `mise.toml`, `fuzz/Cargo.toml` and `fuzz/Cargo.lock`. The night run saves
`target/fuzz` when no cache has that key. Until then, a pull request that changes
one of these files restores the newest earlier cache and builds what differs.

## Seeds

`fuzz/seeds/<target>/` holds the seed corpus: the inputs of the unit tests,
plus binary inputs that `examples/make_seeds.rs` generates (ELF images for each
loader class, master boot records, a LittleFS image, crash records and DNS
responses). The four `vfs_path` seeds, the five `mqtt_command` seeds and the `graphics_call` seed are written
by hand: the generator does not produce them and `fuzz:seeds` does not change
them. The `graphics_call` seed `grid_axis_without_track` is the crash input of
[core#1188](https://github.com/xila-project/core/issues/1188). The `little_fs`
seed `move-tag-on-disk` is the crash input of
[core#1281](https://github.com/xila-project/core/issues/1281). The `little_fs`
seed `invalid-metadata` is written by hand for
[core#1342](https://github.com/xila-project/core/issues/1342): it holds an
attribute with an unknown kind, a short attribute and a name that is not UTF-8.
`fuzz:seeds` does not change these two seeds. `fuzz:run` copies the seeds into
the corpus before each run. No target uses the network.

## Targets

| Target | Parser under test | Source of the data |
| --- | --- | --- |
| `http_framing` | `xila_http::framing`: response head and body decoder, whole and in pieces | HTTP server |
| `http_response` | `HttpResponseParser`, `parse_header`, `get_body`, `Url::parse` | HTTP server |
| `http_server` | Request head, partial input and response header validation | HTTP client |
| `dns_response` | smoltcp 0.14 DNS socket, through an interface and one query | DNS server |
| `sntp_configuration` | SNTP configuration reader (`network` `fuzzing` feature) | Storage |
| `multicast_dns_configuration` | Multicast DNS configuration reader (`network` `fuzzing` feature) | Storage |
| `mqtt_command` | MQTT client device command frame parser (`network` `fuzzing` feature) | Guest applications |
| `multicast_dns_answer` | Reader of the answer to a `.local` lookup (`network` `fuzzing` feature) | Network |
| `multicast_dns_message` | Multicast DNS packet reader and answer writer (`network` `fuzzing` feature) | Network |
| `native_loader` | native ELF loader for the native, Arm, RISC-V and Xtensa classes (`native_loader` `fuzzing` feature) | Storage, package |
| `time_zone` | POSIX TZ string parser and the conversions on the parsed zone | Configuration, `TZ` variable |
| `local_time_configuration` | time zone configuration reader `Setting::from_json` | Storage |
| `account_records` | user and group record readers (`authentication` `fuzzing` feature) | Storage |
| `path` | `Path` and `PathOwned` parsing and normalization | Wasm guest |
| `vfs_path` | confined `*_beneath` path resolution of the virtual file system on LittleFS, with a confinement oracle | Wasm guest |
| `little_fs` | LittleFS mount, directory walk, reads and writes on a hostile image | Storage |
| `mbr` | master boot record reader and partition devices | Storage |
| `crash_record` | XCR1 crash record reader, writer round trip and reset reason completion | Retained memory, storage |
| `debug_protocol` | debug protocol request and screenshot metadata decoding and validation | Debug client |
| `console_protocol` | console line splitting, frame decoding and message round trips | Serial console |
| `graphics_call` | graphics call executor with a Wasm linear memory transport | Wasm guest |

## Limitations

- The 32-bit loader classes run on the 64-bit host, so address arithmetic uses
  a 64-bit `usize`. Wrapping that only occurs with a 32-bit `usize` is not
  covered.
- The `cc` crate builds the LittleFS and LVGL C code with AddressSanitizer.
  `fuzz:run` also adds coverage counters to it (`CFLAGS`), which needs
  `clang` as the C compiler (`CC=clang`). A plain `cargo fuzz run` without
  these variables fuzzes the C code without coverage guidance.
- `graphics_call` builds LVGL without coverage counters. With them, the
  linker keeps unused LVGL functions such as `lv_fs_path_join`, which need
  `lv_strlcpy`, and Core does not provide it.
- `graphics_call` keeps one LVGL instance for the whole run, so a crash can
  depend on earlier inputs. Replay the corpus in one process to reproduce it:
  libFuzzer runs file arguments in order.
