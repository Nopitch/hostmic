# hostmic — architecture

Where things are, and which file to open to change them. The reasons are in
[decisions.md](decisions.md), the rules in [PLAN.md](../PLAN.md#architecture), the trust
boundaries in [security-assurance.md](security-assurance.md#22-trust-boundaries-and-attack-surface).

## How the audio flows

```
 host application                       kernel                              Windows
┌──────────────────┐   ADVANCE   ┌───────────────────┐  position   ┌──────────────────────┐
│ hostmic (Player, │ ──────────▶ │ hostmic-driver    │ ──────────▶ │ audio engine         │
│ or Host)         │             │ (PortCls, WaveRT) │             │ → recording programs │
└────────┬─────────┘             └───────────────────┘             └──────────▲───────────┘
         │ writes frames        ┌─────────────────────┐        reads frames   │
         └────────────────────▶ │ one shared buffer   │ ──────────────────────┘
                                └─────────────────────┘
```

The driver owns the buffer and never writes audio into it: it only zeroes it. The host writes
frames, then sends `ADVANCE`, which moves the position the audio engine reads up to. Without a
host, the microphone shows as unplugged.

## The crates

An arrow means "depends on".

```
hostmic-driver ──▶ hostmic-driver-core ──▶ hostmic-abi
      ├──────────▶ hostmic-abi
      └──────────▶ hostmic-sys

hostmic-ctl, hostmic-test-host, hostmic-measure ──▶ hostmic ──▶ hostmic-abi
hostmic-handle-check, hostmic-ioctl-fuzz ─────────────────────▶ hostmic-abi
hostmic-capture-check (no hostmic crate)

fuzz/ (a workspace of its own) ──▶ hostmic-driver-core, hostmic-abi
```

| Package | Directory | Role | Runs in | License |
|---|---|---|---|---|
| `hostmic-abi` | `abi/` | The contract between driver and host: interface GUID, control codes, byte layouts. No dependency, no `unsafe` | both | MIT OR Apache-2.0 |
| `hostmic-driver-core` | `driver-core/` | The driver's decisions as plain arithmetic: validation, positions, packets, buffer geometry. No kernel call, no `unsafe` | kernel, and any OS for its tests | MS-PL |
| `hostmic-driver` | `driver/` | The kernel driver: everything that calls Windows | kernel | MS-PL |
| `hostmic-sys` | `hostmic-sys/` | Bindings to the WDK's audio headers, generated at build time, and one small C routine | kernel | MIT OR Apache-2.0 |
| `hostmic` | `host/` | The host library: `Player`, and `Device` and `Host` below it | Windows, user mode | MIT OR Apache-2.0 |
| `hostmic-ctl` | `tools/hostmic-ctl/` | Prints the stream's state and the driver's counters | Windows, user mode | MIT OR Apache-2.0 |
| `hostmic-test-host` | `tools/test-host/` | Plays a tone into the microphone | Windows, user mode | MIT OR Apache-2.0 |
| `hostmic-capture-check` | `tools/capture-check/` | Records the microphone as an application does and checks the tone | Windows, user mode | MIT OR Apache-2.0 |
| `hostmic-measure` | `tools/measure/` | Measures latency and discontinuities, under load too | Windows, user mode | MIT OR Apache-2.0 |
| `hostmic-handle-check` | `tools/handle-check/` | Checks the driver's rules on handles, with raw requests | Windows, user mode | MIT OR Apache-2.0 |
| `hostmic-ioctl-fuzz` | `tools/ioctl-fuzz/` | Fuzzes the host interface from user mode, in the test VM | Windows, user mode | MIT OR Apache-2.0 |

The contract is a crate of its own so that a host links nothing under MS-PL. Logic goes in
`hostmic-driver-core` whenever it needs no kernel call: there it is tested and fuzzed on any
system, while `hostmic-driver` is only tested in the VM.

## To change X, open Y

| To change | Open |
|---|---|
| A request between host and driver: its code or its layout | `abi/src/lib.rs`, with `ABI_VERSION`; then both sides below |
| What the driver accepts in `ATTACH` or `ADVANCE` | `driver-core/src/host.rs` (`attach`, `advance`), and their targets in `fuzz/fuzz_targets/` |
| How a request is received and answered | `driver/src/host_device.rs` (`device_control`) |
| Who may open the host interface | `driver/src/host_device.rs` (`SDDL`, `create_allowed`) and `driver-core/src/host.rs` (`open_allowed`) |
| What the stream and the host share: attachment, position, counters | `driver/src/host_link.rs` |
| The shared buffer, or its mapping into the host | `driver/src/shared_buffer.rs`, `driver/src/host_link.rs`, `hostmic-sys/c/map_user.c` |
| The audio format | `driver-core/src/format.rs`, `SUPPORTED` in `driver-core/src/host.rs`, the descriptors in `driver/src/wave.rs` |
| The capture stream that the audio engine drives | `driver/src/stream.rs`, with `driver-core/src/packet.rs`, `clock.rs` and `buffer.rs` |
| The jack, plugged or unplugged | `driver/src/topology.rs` |
| Loading, starting and removing the driver | `driver/src/lib.rs`, `driver/src/adapter.rs` |
| The device's names, or its installation | `driver/hostmic_driver.inx`; the tests in `driver-core/tests/identity.rs` name the files that must follow, and [CONTRIBUTING.md](../CONTRIBUTING.md#renaming-a-fork) lists what a fork renames |
| Which WDK functions and types are bound | `hostmic-sys/build.rs` |
| The loop that calls the host's callback | `host/src/player.rs`, with the arithmetic in `host/src/clock.rs` |
| How a host attaches and writes without `Player` | `host/src/device.rs`, `host/src/ring.rs` |
| The conversion from `f32` samples | `host/src/convert.rs` |
| The test campaign in the VM | `tools/vm/campaign.ps1`, described in [test-vm.md](test-vm.md) |
| The CI | `.github/workflows/`; `.github/scripts/needs-build.sh` decides whether there is code to check |

A source feeds the microphone without touching any of this: see
["Writing a host"](../README.md#writing-a-host).
