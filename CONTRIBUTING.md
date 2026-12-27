# Contributing to hostmic

Thanks for your interest! hostmic is at an early, experimental stage: read [PLAN.md](PLAN.md)
first, since it is the source of truth for what is being built and in which order.

## Ground rules

- **Never test the driver on your everyday machine.** Use a virtual machine with test signing
  enabled and a snapshot to roll back to. A kernel bug means a blue screen.
- **One notion per pull request**, small enough to review carefully. Kernel code is reviewed line
  by line.
- **Every `unsafe` block carries a `// SAFETY:` comment** stating the invariant that makes it
  sound.
- **Real-time paths** (anything called per audio period) never allocate, lock or do I/O.
- **Security issues go through private reporting**, never public issues: see
  [SECURITY.md](SECURITY.md).
- Everything is in English: code, comments, documentation, commit messages.

## Coding standards

- **Rust code** follows the [Rust Style Guide](https://doc.rust-lang.org/style-guide/) as
  rustfmt applies it, with its default configuration, and the
  [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/) for public items.
- **Lints**: clippy's `all` group is denied and `pedantic` enabled for every crate; in the
  driver, `unsafe_op_in_unsafe_fn`, `undocumented_unsafe_blocks` and
  `multiple_unsafe_ops_per_block` are forbidden (one unsafe operation per block, each with its
  `// SAFETY:` comment). An exception is a local `#[allow(…, reason = "…")]` that says why.
- **Documentation**: every public item has a doc comment (`missing_docs`); comments explain
  why, not what.
- **GitHub Actions workflows** pass [zizmor](https://docs.zizmor.sh/): least-privilege
  permissions, actions pinned by full commit SHA, no untrusted data expanded in scripts.

CI enforces all of it on every pull request (`cargo fmt --all --check`,
`cargo clippy --all-targets --locked -- -D warnings`, zizmor).

## Maintainer availability

hostmic has one maintainer, working on it in spare time ([GOVERNANCE.md](GOVERNANCE.md)). Expect a
first answer to an issue or a pull request within **7 days**: an acknowledgement, a question, or
a reason why it does not fit. A review can take longer; a pull request is never left without an
answer. Security reports follow their own timeline ([SECURITY.md](SECURITY.md)).

## What helps most now

hostmic is experimental ([PLAN.md](PLAN.md) has the roadmap and what comes next). The most
useful contributions today:

- **Testing in a virtual machine** on Windows versions and hardware set-ups the maintainer does
  not have, following [docs/test-vm.md](docs/test-vm.md), and reporting what you measured
  (`hostmic-ctl status`, `capture-check`).
- **Reviewing kernel code**: pull requests that touch the driver are read line by line, and a
  second pair of eyes is welcome on any of them.
- **Documentation**: what was unclear, wrong or missing when you set it up.
- **Hosts**: applications that feed the microphone, and feedback on the host library
  (`hostmic`, in `host/`) and its contract with the driver (`hostmic-abi`) before the first
  release settles them.

Issues labeled [`good first issue`](https://github.com/Nopitch/hostmic/labels/good%20first%20issue)
are small and self-contained. Questions go to
[Discussions](https://github.com/Nopitch/hostmic/discussions), bugs to issues.

## Workflow

1. Open an issue to discuss anything non-trivial before writing code.
2. Fork, create a branch, open a pull request against `main`.
3. The required checks must pass. Pull requests are squash-merged by the maintainer.

## Build and test

Requirements (Windows 10 or 11, x64), the same as the `driver` CI job:

- Rust through [rustup](https://rustup.rs/); the toolchain version is pinned in
  `rust-toolchain.toml` and installed automatically, with rustfmt and clippy.
- The MSVC build tools and the Windows SDK: Visual Studio (Community is enough) or Build Tools
  with the "Desktop development with C++" workload.
- The Windows Driver Kit 10.0.26100 (CI installs it from NuGet, `Microsoft.Windows.WDK.x64`
  10.0.26100.6584).
- LLVM for bindgen: `libclang.dll`, found through `LIBCLANG_PATH` (for example
  `C:\Program Files\LLVM\bin`).
- `cargo install cargo-wdk --version 0.2.0 --locked`.

Rust dependencies are crates from crates.io, pinned in `Cargo.lock` and fetched by Cargo.

- Build and package the driver: `cargo wdk build` (cargo-wdk 0.2.0). The test-signed package
  lands in `target/debug/hostmic_driver_package/`. Keep `target/` inside the checkout:
  `wdk-build` reads the WDK configuration from the workspace above it.
- Lint: `cargo fmt --all --check` and `cargo clippy --all-targets --locked -- -D warnings`.
- Unit tests: `cargo test --locked`. CI runs all of the above on every pull request.
- The driver itself is only tested in a virtual machine: [docs/test-vm.md](docs/test-vm.md).
- Fuzzing: `fuzz/` holds [cargo-fuzz](https://rust-fuzz.github.io/book/cargo-fuzz.html)
  targets for the validation of untrusted input. They need the nightly toolchain pinned in
  `.github/workflows/fuzz.yml` and cargo-fuzz 0.13.2 (on Windows, also MSVC's AddressSanitizer,
  see the cargo-fuzz book); for example `cargo +nightly-2026-10-26 fuzz run attach --
  -max_total_time=60`, and `cargo fuzz list` for the targets. The `fuzz` CI job runs each
  target for 60 s on every pull request and 10 minutes every week.

### Without Windows

Only `hostmic-driver` and `hostmic-sys` need the WDK. From Linux or macOS, with only rustup and
a C toolchain (for the linker), you can lint and type-check everything else for Windows, and run
the unit tests of the contract and of the driver's pure logic:

```sh
rustup target add x86_64-pc-windows-msvc
cargo fmt --all --check
cargo clippy --workspace --exclude hostmic-driver --exclude hostmic-sys --all-targets --locked --target x86_64-pc-windows-msvc -- -D warnings
cargo test --locked -p hostmic-abi -p hostmic-driver-core
```

This does not build the driver, link or run the Windows programs, or run the tests of the host
crate and the tools, which need Windows. The `driver` CI job covers the build, the lints and
the tests on every pull request; the driver's behavior is still only tested in the virtual
machine.

## Tests

New functionality comes with automated tests. Logic that needs no kernel call lives in a crate
that runs on the build machine, such as `hostmic-driver-core`, and gets unit tests there; when
it handles input from user mode or from PortCls, it also gets a fuzz target in `fuzz/`. Code
that only runs in the kernel gets a reproducible procedure in [docs/test-vm.md](docs/test-vm.md),
with what to expect. A pull request says how it was tested.

## Renaming a fork

This is for a fork you install or publish under another name, not for a fork made to open a pull
request. Windows and the hosts tell drivers apart by the identifiers below. Two drivers that
share them cannot be told apart on one machine: a host may attach to the wrong one, and
installing one may replace the other.

**Change all of these.** Generate new GUIDs, never edit an existing one.

| Identifier | Now | Where |
|---|---|---|
| Interface GUID, which hosts look for | `{B2BFAFAE-4F0A-4295-B39B-E6B9F62EE08A}` | `abi/src/lib.rs`: the constant, its comment and its test |
| Device class GUID of the host interface | `{FEFD76E2-6428-43C6-A8E1-776C497C8CB4}` | `driver/src/host_device.rs` |
| Device ID of the host interface | `HOSTMIC\Host` | `DEVICE_ID` in `driver/src/host_device.rs`; `tools/vm/` |
| Hardware ID | `ROOT\hostmic` | the INF, `driver/hostmic_driver.inx`; `tools/vm/` |
| Service | `hostmic` | the INF (`AddService`); `tools/vm/` |
| Driver file | `hostmic_driver.sys` | the package's name in `driver/Cargo.toml`, from which Cargo derives it, and `Cargo.lock`; the INF and its file name; `tools/vm/`; `.github/` |

**Change what people see**, so that they know which driver they have:

- the names in the INF's `[Strings]` (device, service, provider, disk, filters), and
  `DESCRIPTION` in `driver/src/host_device.rs`;
- the endpoint's name that the tools look for by default: `tools/capture-check/src/main.rs`,
  `tools/measure/src/main.rs`, `tools/ioctl-fuzz/src/suspend.rs`;
- the repository's address and its maintainer: `Cargo.toml`, `README.md`, `SECURITY.md`,
  `CODE_OF_CONDUCT.md`, `GOVERNANCE.md`, `.github/CODEOWNERS`, `.github/ISSUE_TEMPLATE/`;
- the commands in `README.md`, `docs/test-vm.md` and this file.

**Keep** the license texts and the copyright notices.

`cargo test --locked -p hostmic-driver-core` then compares the driver file, the service, the
hardware ID, the device ID and the device's name between Cargo, the INF, the driver and the
scripts, and fails on a partial rename. It checks neither the GUIDs nor the documents: search
for the old values. Then test your driver in a virtual machine
([docs/test-vm.md](docs/test-vm.md)). Two renamed drivers side by side have not been tried yet.

## Licensing of contributions

By contributing, you agree that your contribution is licensed under the license of the crate it
belongs to: the Microsoft Public License (MS-PL) for the driver, MIT OR Apache-2.0 for the host
library and for everything else, but for the code of conduct (see [LICENSE.md](LICENSE.md)). A new
crate under another license needs an entry in [`REUSE.toml`](REUSE.toml).

**Every commit is signed off** under the [Developer Certificate of Origin 1.1](https://developercertificate.org/):
the `Signed-off-by: Your Name <your@email>` line certifies that you wrote the change or have
the right to submit it under the project's licenses. Add it with `git commit -s` (or
`git commit --amend -s`, `git rebase --signoff main` for existing commits). The required `dco`
check rejects a pull request with an unsigned commit.

## Code of conduct

This project follows the [Contributor Covenant](CODE_OF_CONDUCT.md).
