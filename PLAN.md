# hostmic — plan

This file is the source of truth for the project: read it before proposing anything, update it
when a decision changes. One notion per pull request.
The journal of the finished milestones (M0 to M6) is in [docs/history.md](docs/history.md), and
[docs/decisions.md](docs/decisions.md) indexes the lasting decisions with their reasons.

## Goal

A Windows kernel driver, written in Rust, that exposes **one capture endpoint** (a microphone)
whose audio is supplied by a **user-mode host application** through a shared ring buffer, the host
providing the clock. Signed through Microsoft attestation (via an open-source signing programme),
so that it loads with Secure Boot enabled, on any Windows 10/11 x64 machine.

First user: Résonnance (not public yet), a real-time audio processing application, which today
writes into a virtual cable (VAC, VB-Cable) to reach other applications.

### Target, from measurements

Measured on 2026-11-08 with the Thin Audio Gateway demo, which uses the same architecture
(host-fed WaveRT microphone, host thread registered with MMCSS, shared-mode WASAPI reader as
most communication and recording applications use):

| | write → read | under load (16 saturated threads, 30 s) |
|---|---|---|
| host poll 5 ms | median 10.8 ms | 0 discontinuities |
| host poll 2 ms | median 9.6 ms | 0 discontinuities |

For comparison, VAC needs ~42 ms round trip (15 ms exclusive output period) and drops out under the
same load below 15 ms. **hostmic is done when it matches the first table.** The ~10 ms floor is the
Windows audio engine period.

### Non-goals

- No audio processing in the driver.
- No render (speaker) endpoint at first: that would rebuild a virtual cable.
- Not a clone of Thin Audio Gateway: no code, header or binary from it is used or read beyond its
  public documentation.

## Architecture

### Driver (kernel, `no_std` Rust, MS-PL)

- **Model:** PortCls with a WaveRT miniport, as in Microsoft's `simpleaudiosample` (capture path
  only) plus a topology miniport. ACX (the newer KMDF-based model) is set aside: Windows 11 only,
  fewer virtual-device examples; to reconsider once the WaveRT version works.
  *Reconsidered (2026-11-09, the WaveRT version works since M5):* WaveRT stays at least through
  M8. PortCls is not deprecated (Microsoft recommends ACX for new hardware drivers; WaveRT
  remains supported and underlies the existing ones); ACX would drop Windows 10; windows-
  drivers-rs has no ACX bindings either, so it would not spare the generated bindings; and
  rewriting the driver's core now, while M6 hardens it for signing (M7), would be the riskiest
  moment for it.
  What ACX would bring (framework objects instead of the hand-built COM plumbing, less
  `unsafe`) changes nothing a user sees. To weigh again after M8.
- **Bindings:** `wdk-sys` 0.5 (windows-drivers-rs, checked 2026-11-08) covers WDM/KMDF, HID, USB,
  storage… but not `portcls.h`, `ks.h` or `ksmedia.h`. A `hostmic-sys` crate (MIT OR Apache-2.0,
  like `wdk-sys`: generated from the WDK headers, no sample code) generates them with bindgen,
  through `wdk-build`, restricted to what the driver uses.
- **COM-style interfaces:** PortCls calls the miniport through C++ interfaces (`IUnknown`,
  `IMiniportWaveRT`, `IMiniportWaveRTStream`, `IMiniportTopology`…). They are implemented in Rust
  as `#[repr(C)]` structs whose first field is a vtable pointer, with explicit reference counting.
  Every `unsafe` block carries a `// SAFETY:` comment stating the invariant.
- **Static descriptors:** filter, pin, node and property tables (`PCFILTER_DESCRIPTOR` and
  friends) are `static` Rust data, built once, never mutated.
- **Host interface:** a device interface with its own GUID, found with
  `CM_Get_Device_Interface_List` and opened with `CreateFile`, registered on a raw child PDO
  that the adapter enumerates (M4 design below); `DeviceIoControl` requests to attach as host
  with a format range and a notification event, read the stream state, advance the position,
  read counters, detach. The ring buffer the audio engine reads is mapped into the host process
  only, for as long as the host stays attached.
- **No host, no microphone:** without a host, the pin reports its jack as disconnected
  (`KSPROPERTY_JACK_DESCRIPTION`), so Windows shows it unplugged instead of a silent device.
- **One host at a time.** Other processes of the same users may open the interface to read its
  state and counters. The handle's cleanup unmaps the buffer and marks the pin unplugged if the
  host dies.

### Host library (user mode, Rust, MIT OR Apache-2.0)

- Crate `hostmic`: find and open the driver, attach as host, choose the format (48 kHz, 16-bit,
  stereo first), get a safe view of the ring buffer, advance the position.
- A reference host loop, clocked by QPC like Thin Audio Gateway's, registered with MMCSS
  ("Pro Audio"). Later: let the caller drive the clock (Résonnance wants to follow its physical
  microphone, to remove clock drift), with a clock correction ratio the caller can read and
  adjust at run time, as Virtual Audio Cable offers.
- A C header next to the Rust API: professional hosts are often C++ applications (after M8,
  once a real host has settled the API).
- Tools in the style of Virtual Audio Cable's control panel: plain text, every setting and
  counter visible with its unit (formats, stream state, overflows, underflows, rejected
  requests), factual messages; no decoration.
- Real-time rule in the host's audio path: no allocation, no lock, no I/O.

### Security

A driver that maps memory into a user process is a classic source of vulnerabilities. Rules:

- Validate every IOCTL input size and value; reject everything unexpected.
- The host interface is restricted to the system, administrators and interactive users. The
  Kernel Streaming filters keep the usual audio-device access (the INF's SDDL, as in
  Microsoft's sample): the audio service and applications must open them. Every device object
  of a PnP stack shares one security descriptor, so the host interface lives on a device object
  of its own: a raw child PDO created with `IoCreateDeviceSecure`, whose descriptor
  administrators can override in the registry through its class GUID (for a host running as a
  service, for example).
- Map only the client buffer, only into the attached host, with user-mode probing inside
  structured exception handling; unmap on cleanup.
- Compatible with Memory Integrity (HVCI): non-executable pool, no RWX mappings.
- Driver Verifier enabled in the test VM; static analysis (CodeQL) before any signing request.

## Development environment

- **Never on an everyday machine.** Test signing needs Secure Boot off, which also breaks games
  protected by anti-cheats such as BattlEye.
- A Hyper-V virtual machine (Windows 11 Pro), test signing on, kernel debugging over the network
  (KDNET), snapshots before each driver install.
- Host build machine: Visual Studio with the WDK (or the eWDK) and LLVM/Clang for bindgen, as
  required by windows-drivers-rs (re-read its README at M1 for exact versions).
- Rust toolchain pinned in `rust-toolchain.toml`, bumped on purpose only.
- **CI** (GitHub-hosted runners only; actions pinned by SHA; read-only tokens by default):
  - caches only in pull-request and `main` CI, written by pushes to `main` only, keyed on
    exact versions (the WDK, with its NuGet SHA-512 checked on every run; cargo-wdk; the
    toolchain; LLVM; `Cargo.lock`), with the workspace's own crates removed before saving;
    never in a release workflow (M7);
  - required checks never filtered by path (a check that never reports blocks merging): a
    job that has nothing to do succeeds quickly instead, and a fan-out (the fuzz targets, one
    job each) reports through an aggregate job, named after the required check, that fails
    unless every job succeeded;
  - no third-party action where a few lines of shell do (change detection, aggregation): the
    2025 compromise of `tj-actions/changed-files` is the reason;
  - Driver Verifier, HLK and SDV need a machine that loads the driver and reboots: they run in
    the test VM (M6), as open-source driver projects run them outside GitHub-hosted runners.

## Milestones (one notion per pull request)

Finished milestones are summarized below; their journal — design notes, done notes,
measurements, lessons — moved unchanged to [docs/history.md](docs/history.md).

- **M0, bootstrap** (done 2026-11-08): README, plan, licences. [History](docs/history.md#m0-bootstrap)
- **M1, toolchain proof** (done 2026-11-08): a minimal Rust KMDF driver from windows-drivers-rs' samples builds, installs and logs a message in the VM. [History](docs/history.md#m1-toolchain-proof)
- **M2, audio bindings** (done 2026-11-08): `hostmic-sys`, bindgen over the PortCls/KS headers, with the subset used by `simpleaudiosample`'s capture path. [History](docs/history.md#m2-audio-bindings)
- **M3, a microphone that plays a tone** (done 2026-11-08): the adapter, the WaveRT capture miniport and the topology miniport, the driver filling the buffer with a sine. [History](docs/history.md#m3-a-microphone-that-plays-a-tone)
- **M4, the host interface** (done 2026-11-09): IOCTLs, buffer mapping, host-advanced position, unplugged without a host. [History](docs/history.md#m4-the-host-interface)
- **M5, the host crate** (done 2026-11-09): the `hostmic` API, the reference loop, examples; latency and load tests. [History](docs/history.md#m5-the-host-crate)
- **M6, hardening** (done 2026-11-10): security review, Driver Verifier, HVCI, sleep and resume, host crash, endurance. [History](docs/history.md#m6-hardening)

- **M7, signing:** submit to an open-source signing programme, then install on a real machine
  with Secure Boot on. OSSign signs kernel drivers through Microsoft attestation. Its published
  criteria (read 2026-11-08; applications were then suspended because of a backlog):
  - an OSI-approved license, all released code public;
  - an actively maintained project with a demonstrable user base or community, and **at least
    6 months of activity** of the account and the project: the repository was created on
    2026-11-08, so not before May 2027;
  - **public automation**: a build pipeline where the whole build is verifiable and each
    release binary is linked to its source, with code quality checks. Before applying, add a
    release workflow: a `v*` tag builds the package on GitHub-hosted runners, attaches it to
    the GitHub release and publishes a build provenance attestation;
  - no commercial focus (possible on request) and no political or controversial purpose.
  Fallback if refused: Microsoft attestation signing through a Partner Center hardware
  developer account, which requires an EV code-signing certificate (yearly cost).
  *Microsoft's pages, read 2026-11-09 ("Driver signing options" and "Attestation sign Windows
  drivers", both updated 2026-04-14; "Register for the Microsoft Windows Hardware Developer
  Program", updated 2026-08-13):*
  - attestation is still titled "for testing scenarios" ("For testing purposes only, you can
    submit your drivers for attestation signing"), but none of the restrictions listed blocks
    hostmic: no Windows Update for retail audiences (hostmic is a root-enumerated device
    installed from GitHub releases); Windows 10 Desktop and later only (Windows Server 2016 and
    later loads only HLK-tested drivers); not Windows Certified, yet "Windows trusts the
    driver", so it loads with Secure Boot on;
  - registration requires an organization: an EV certificate (to register only, not to sign the
    driver), a Microsoft Entra ID global administrator, company details (D-U-N-S number or
    manual entry), a legal contact with authority to sign agreements, then a questionnaire about
    the business. An EV certificate is issued to a legal entity, so this path needs one (a sole
    proprietorship, if the certificate authority accepts it for EV);
  - **still to read**: the Code Signing Agreement accepted at registration, which decides
    whether attestation-signed drivers may be distributed to users. If not, WHCP (HLK testing)
    is the only path.
  *The release workflow's rules (2026-11-09, from a survey of open-source driver CI — windows-
  drivers-rs, Windows-driver-samples, ovpn-dco-win, WinFsp, virtio-win — and of GitHub's,
  zizmor's, SLSA's and Scorecard's guidance):*
  - **No cache at all**: `cache-mode: none` at workflow level, no `actions/cache`, no setup
    action with caching; the CI's caches (written by `main`, restored by pull requests) never
    reach a release. Everything is rebuilt from pinned sources: the WDK from NuGet with its
    SHA-512 checked, cargo-wdk `--locked`, the driver `--locked`. zizmor (1.31 or later)
    checks the cache rule; SLSA Build L3 requires that a build's output not depend on a cache
    another build could write.
  - **Two jobs**: a build job with a read-only token and no secret; a publishing job that
    downloads its artifact, attests and publishes, and alone holds `contents: write`,
    `id-token: write` and `attestations: write`. Never an artifact or a cache from a pull
    request.
  - **A `release` environment**: deployment restricted to `v*` tags, a required reviewer (the
    maintainer: a deliberate confirmation step, even alone), no administrator bypass; its
    secrets are released only after approval.
  - **What is built**: the release profile, packaged without test signing (`--sign-mode off`,
    since Microsoft regenerates the catalog), with the `.pdb` that attestation submissions
    require; the CI already builds and checks it on every pull request.
  - **What is published**: the package, an SBOM and the provenance (`actions/attest`) as
    release assets, the provenance also as an `*.intoto.jsonl` asset (Scorecard's
    Signed-Releases check reads assets, not GitHub's attestation store); release notes; the
    checksums.
  - The badge requirements on releases (below, "OpenSSF Best Practices badge") apply as well.
- **M8, Résonnance:** in Résonnance's repository, an output "Résonnance microphone (hostmic)"
  replacing the virtual cable. Two topics, one pull request each: the caller-driven clock
  (#69, designed below), then Résonnance on the low layer in the test VM (#70), whose side of
  hostmic is the ABI corrections it calls for.
  *Design of #69, the caller-driven clock (2026-12-20):*
  - **Why.** The reference loop is clocked by the performance counter. A host that forwards a
    physical microphone has another clock, the microphone's; two clocks drift apart, so the
    buffer slowly fills or empties and, sooner or later, a period is dropped or repeated. Such
    a host advances hostmic at its own pace and corrects the residual drift.
  - **The caller drives; the crate decides.** The low layer already lets the caller drive:
    `Host::write` copies frames and advances when called, so a host with a loop of its own
    needs no `Player`. What #69 adds is the decision code around it, in a new module
    (`host/src/drive.rs`, no system calls): given the caller's block (its frames and the
    caller-clock timestamp of its first frame), a `Drive` state returns how many frames to
    write now and whether any are dropped or repeated, and the caller's thread executes the
    write. The `Player` and its timer stay the default for hosts without their own clock.
  - **The correction ratio.** A signed parts-per-million figure in an `AtomicI32`, clamped to
    ±50 000 ppm (±5 %), default 0: how far the caller's clock runs from the stream's nominal
    rate, (caller − nominal) / nominal × 10⁶. The caller measures its clock against the
    performance counter (a pure helper estimates the ppm from two anchor pairs) and reads and
    adjusts the ratio at run time (`Drive::correction_ppm`, `Drive::set_correction_ppm`), as
    professional virtual cables offer. The policy spreads what the ratio implies evenly over
    time, with a Bresenham accumulator: +1000 ppm at 48 kHz drops one frame every 20 ms
    (a fast caller clock fills the buffer, so positive ppm drops; negative ppm repeats), not
    48 frames at once.
  - **The fill level.** The steady-state ratio cannot know the residual error, so the policy
    also watches the buffer's fill level: frames the host advanced that the audio engine has
    not read yet. Only the driver knows the engine's read position, so the ABI grows one
    counter, `Stats::frames_buffered`, computed in the driver from its read cursor (the ABI
    version is bumped; the driver, `hostmic-abi` and the crate move together). Above a high
    watermark the policy drops whatever the ratio did not already; below a low watermark it
    repeats the last frame; between them the ratio alone rules. The watermarks are fractions
    of the buffer (defaults: a quarter and three quarters), set at attach.
  - **Counters.** The driven mode reports, read from any thread like `PlayerStats`:
    `correction_ppm`, `frames_buffered` (from the driver's `Stats`), frames written, dropped
    and repeated, and the existing refusals. The ratio's value and the fill level are thus in
    the counters, as #69 asks.
  - **The real-time rule holds.** The caller's audio thread only reads atomics (the ratio, the
    policy's accumulator) and writes; a control thread, outside the real-time path, reads
    `GET_STATS` at about 10 Hz and trims the ratio and the watermarks. No allocation, no lock,
    no I/O in the audio path.
  - **Drop/repeat first, resampling later.** Dropping or repeating a frame clicks; linear
    resampling would not, but it is more code in the real-time path. #69 ships drop/repeat,
    pure and unit-tested; if the VM measurements hear the clicks, resampling is a follow-up.
  - **`measure` gains a drifting clock.** `measure drift --ppm ±1000` feeds the driven path a
    synthetic caller clock off by a set amount (±0.1 %) and runs the correction loop; done
    when it runs 30 minutes in the test VM with 0 crackle and the fill level staying in
    bounds (the VM runs are the maintainer's).
  - **Fuzzing.** The policy's pure functions take caller-controlled values (ppm, fill level,
    block sizes): fuzz targets in `fuzz/` cover them, as the ABI decoders are covered.
  Pull requests, one at a time: the ABI counter (`Stats::frames_buffered`, driver and
  `hostmic-abi` together); the crate's driven clock (module, ratio, policy, counters); the
  policy's fuzz target; `measure drift`; the closing notes. Done when the pure parts are
  unit-tested and fuzzed, and `measure drift` runs 30 minutes in the test VM with 0 crackle,
  the fill level in bounds.

## Roadmap

After M6, in this order, one topic at a time. Each topic is a GitHub issue that says why, what
and when it is done; the pull request that does it closes it. GitHub milestones group them, with
no due dates. M8 comes before M7 (the M6 done note, in [docs/history.md](docs/history.md#m6-hardening)).

1. **Documentation for newcomers**, now that the plan's history has its own file (#68, done in
   #115). Documentation-only pull requests, in this order; they fit between the topics below
   and block none of them. Each gets its issue before its pull request:
   - working without Windows: what lints and type-checks from another system, in
     `CONTRIBUTING.md` (#126, done);
   - writing a host: how to depend on the `hostmic` crate before it is on crates.io, in
     `README.md` (#128, done);
   - an index of the lasting decisions, each with its reason, in `docs/decisions.md`
     (#130, done);
   - a map of the crates and of what to open to change what, in `docs/architecture.md`
     (#132, done);
   - the identifiers a fork must rename, in `CONTRIBUTING.md`, with tests that compare them
     between Cargo, the INF and the scripts (a text search misses some) (#134, done);
   - the license of every file in machine-readable form, in `REUSE.toml`
     (#137, done).
2. **M8, the first real host** (GitHub milestone "M8: first real host"):
   - a clock driven by the caller in the host crate, with a correction ratio, for a host clocked
     by a physical microphone (#69, carried over from M5; design in PLAN.md, M8);
   - Résonnance on the low layer, in the test VM, measured against the virtual cable it replaces;
     hostmic's side is the ABI corrections it calls for (#70);
   - with them, a script that checks the build prerequisites, also run by the `driver` job, and
     the host crate's pure modules tested outside Windows (issues to open).
3. **0.1, a test release** (GitHub milestone "0.1: test release"):
   - the release workflow: a `v*` tag builds, attests and publishes the package, by the rules
     M7 already sets (#71);
   - a 0.1.0 pre-release for test VMs, test-signed, with an installation guide that warns
     never to turn Secure Boot off on an everyday machine; how its test certificate reaches
     users (generated by the build, never committed) is decided there and written here (#72);
   - `hostmic-ctl install` and `uninstall`, without devcon (#73);
   - `hostmic` and `hostmic-abi` published on crates.io (#74).
4. **After 0.1** (GitHub milestone "After 0.1"):
   - the PortCls and Kernel Streaming bindings proposed to windows-drivers-rs (#75);
   - the endpoint's name chosen by the host (#76);
   - ETW (TraceLogging) instead of `DbgPrint` in the release driver (#77);
   - more formats: 44.1 and 96 kHz, 24-bit, 32-bit float, mono (#78);
   - a C header and a C++ host example, once a real host has settled the API (#79);
   - a VST3 plugin that sends a digital audio workstation's output bus to the microphone, for
     people who do not write code; it needs the clock driven by the caller (#69) and a choice
     on formats (#78) (#141);
   - a script that creates the test VM, once there are outside testers (issue to open).
5. **M7, signing** (above), once those are done.

Also open, outside that order: saying which process holds the host interface when an `ATTACH`
is refused (#81).

## OpenSSF Best Practices badge

Project entry: <https://www.bestpractices.dev/projects/16465>; the README shows the Baseline
badge. Status on 2026-11-08, after the governance and security documents (GOVERNANCE.md,
SECURITY.md, docs/security-assurance.md), the DCO and the `dependencies` and `dco` required
checks:

- **Baseline:** level 1 and level 2 met; level 3 at 95%, missing only a non-author approval
  (OSPS-QA-07.01), which needs a second maintainer.
- **Metal:** passing at 99%, missing only release notes (no release yet); silver at 91%,
  missing passing, access continuity and bus factor (single maintainer), 80% statement
  coverage, dynamic analysis of the unsafe code (`dynamic_analysis_unsafe`: Driver Verifier,
  M6), reproducible builds, signed tags and hardening (M6).
- **Update 2026-11-09:** with fuzzing in CI (M4), passing's `dynamic_analysis` is Met.
  `dynamic_analysis_unsafe` stays Unmet, with an updated justification: fuzzing covers the
  safe validation code, not the kernel's unsafe code. The percentages do not change: both
  criteria are suggested ones.
- **M4's close (2026-11-09):** no further criterion is met. What remains needs a release
  (release notes, signed tags, reproducible builds: M7), a second maintainer (bus factor,
  access continuity, non-author approval), a coverage measurement (80% statements), or M6
  (Driver Verifier for `dynamic_analysis_unsafe`, hardening).

**The first release must not be a hand-made one.** Several criteria answered "not applicable"
because no release exists become requirements with it; in particular, OSPS-BR-06.01 (baseline-2)
requires a signed release or a signed manifest of its assets' hashes, so an unsigned release
would lose baseline-2. Before tagging `v0.1.0`, the release workflow (M7) must provide: a
protected `v*` tag (signed if possible), release notes with functional and security changes,
assets named after the version, build provenance attestations, a software bill of materials,
documentation on verifying the assets and their author, a user guide and defect-reporting
guide, the license files with the assets, and a statement of support scope and duration in
SECURITY.md.

## Open questions

- Endpoint naming: the device name is fixed in the INF; the endpoint name per line. Thin Audio
  Gateway names its endpoints at the customer's choice; a name chosen by the host would suit
  hostmic's users.
- Formats beyond 48 kHz, 16-bit, stereo: other rates (44.1 to 192 kHz), 24-bit and 32-bit
  float, more channels, as professional virtual cables offer.
- The `PROPOSEDATAFORMAT` probe: Virtual Audio Cable's log shows the endpoint builder
  (`svchost`) sending the same bare 64-byte `KSDATAFORMAT` and Virtual Audio Cable refusing it
  as too small (0x52 bytes required), while refusing it cost hostmic its endpoint in M3. The
  status returned may be what matters; to investigate, not needed for M4.
- Windows 10 support: keep it if it costs nothing (WaveRT is fine there; ACX would not be).
- PortCls and Kernel Streaming bindings upstream: `wdk-sys` is organized by API family behind
  Cargo features (`gpio`, `hid`, `parallel-ports`, `spb`, `storage`, `usb` in 0.5.2) and has
  none for audio; no windows-drivers-rs issue mentions PortCls or audio (searched
  2026-11-09). `hostmic-sys`'s generated bindings (MIT OR Apache-2.0, from Microsoft's headers,
  depending on nothing else in hostmic) could become an `audio` feature there, where Rust
  driver authors would find them and where they would follow the WDK; its C helper
  (`map_user.c`) and the driver's COM plumbing are hostmic's own and would stay. Not a
  repository of hostmic's: it would double the CI and releases for one maintainer while the
  bindings' surface may still change (M6). After M7, with the bindings proven by a signed
  driver: open a discussion on windows-drivers-rs (the maintainer posts it).
- ARM64: later. The same driver rebuilt for `aarch64`, with the same signing requirement, and
  testing needs ARM64 hardware (Hyper-V on x64 does not run Windows on ARM): after signing,
  not before.
- Signing programme: whether OSSign reopens applications, accepts the project and how long it
  takes; a user base to show by then (a usable public release would help).
- A cross-platform host crate (after M4, with M5): one API for "a virtual microphone fed by
  this application", backed by the hostmic driver on Windows and by a PipeWire source node on
  Linux (an application can already appear there as a microphone, `media.class=Audio/Source`,
  with no driver and no signing); macOS later, where virtual devices are Audio Server plug-ins
  in user space (BlackHole) and distribution needs an Apple Developer ID and notarization.
  Ported drivers for Linux or macOS would bring little: free virtual devices already exist
  there, and only Windows lacks an open-source, host-fed microphone. A portable crate, though,
  would let an application such as Résonnance keep one code path on every platform, and could
  bring Rust audio developers to the project before the Windows driver is signed.

## Prior art and references

- Microsoft driver samples, MS-PL:
  [`audio/simpleaudiosample`](https://github.com/microsoft/Windows-driver-samples/tree/main/audio/simpleaudiosample),
  [`audio/sysvad`](https://github.com/microsoft/Windows-driver-samples/tree/main/audio/sysvad).
- [windows-drivers-rs](https://github.com/microsoft/windows-drivers-rs) (`wdk`, `wdk-sys`,
  `wdk-build`).
- Thin Audio Gateway (public documentation only): the host-fed WaveRT design and its measured
  latency.
- [Leyline](https://github.com/slategraydev/LeylineVirtualAudioDeviceRust): early Rust WaveRT
  driver. **No license** (all rights reserved): read to learn, never copy.
