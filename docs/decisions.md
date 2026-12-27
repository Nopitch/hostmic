# hostmic — decisions

The lasting decisions, one line each, with where to read more. This is an index:
[PLAN.md](../PLAN.md) stays the source of truth, and a pull request that changes a decision
there updates its line here. The date is that of the decision, or of its last review.

## Driver

| Decision | Why | Date | Details |
|---|---|---|---|
| WaveRT through PortCls, not ACX, at least through M8 | ACX would drop Windows 10, has no Rust bindings either and changes nothing a user sees | 2026-11-09 | [PLAN.md, Driver](../PLAN.md#driver-kernel-no_std-rust-ms-pl) |
| Plain WDM, no KMDF | Microsoft's sample uses KMDF only for Bluetooth bypass, which hostmic does not have | 2026-11-08 | [History, M3](history.md#m3-a-microphone-that-plays-a-tone) |
| The host interface has a device object of its own, a raw child PDO | Every device object of a stack shares one security descriptor, and the microphone's must let the audio service in | 2026-11-08 | [PLAN.md, Security](../PLAN.md#security); [History, M4](history.md#m4-the-host-interface) |
| One buffer for the adapter's life, not one per stream | WaveRT frees a stream's buffer when the stream closes, possibly while the host writes into it | 2026-11-09 | [History, M4](history.md#m4-the-host-interface) |
| The host sets the pace; the driver has no clock | It removes the virtual cable's own pace and buffering, which cost latency and dropouts | 2026-11-08 | [README](../README.md#hostmic); [PLAN.md, Goal](../PLAN.md#goal) |
| One host at a time | Economy of mechanism: one writer of the position, no lock in the real-time path | 2026-11-08 | [Assurance case, 2.3](security-assurance.md#23-secure-design-principles-applied) |
| No host, no microphone: it shows as unplugged | Windows would otherwise offer a microphone that only gives silence | 2026-11-08 | [PLAN.md, Driver](../PLAN.md#driver-kernel-no_std-rust-ms-pl) |
| Overflow checks stay on in release builds | A wrong size or position stops the system where it happens instead of corrupting memory silently | 2026-11-09 | [History, M6](history.md#m6-hardening) |

## Host library

| Decision | Why | Date | Details |
|---|---|---|---|
| Two layers: `Player`, and the protocol made safe below it | Most hosts want a ready loop; some have a loop and a clock of their own | 2026-11-09 | [History, M5](history.md#m5-the-host-crate) |
| A host with its own clock drops or repeats frames at first, without resampling | Resampling would avoid clicks, but it is more code in the real-time path | 2026-12-20 | [PLAN.md, M8](../PLAN.md#milestones-one-notion-per-pull-request) |
| The C header waits until after M8 | A real host must settle the API first | 2026-11-09 | [History, M5](history.md#m5-the-host-crate) |

## Project

| Decision | Why | Date | Details |
|---|---|---|---|
| MS-PL for the driver, MIT OR Apache-2.0 for what a host links | The driver derives from Microsoft's MS-PL samples; the contract and the host library are original code | 2026-11-08 | [LICENSE.md](../LICENSE.md) |
| The driver is only loaded in a test VM until it is signed | Test signing needs Secure Boot off, which weakens a machine and breaks some games' anti-cheats | 2026-11-08 | [PLAN.md, Development environment](../PLAN.md#development-environment) |
| No cache in the release workflow | A release must not depend on a file that another build could write | 2026-11-09 | [PLAN.md, M7](../PLAN.md#milestones-one-notion-per-pull-request) |
| M8 (a first real host) before M7 (signing) | A real host settles the interface first; once signed, each change to it costs a new submission | 2026-11-10 | [PLAN.md, Roadmap](../PLAN.md#roadmap); [issue #70](https://github.com/Nopitch/hostmic/issues/70) |
| The PortCls bindings stay in this repository for now | A second one would double the CI and the releases while the bindings may still change | 2026-11-09 | [PLAN.md, Open questions](../PLAN.md#open-questions) |
