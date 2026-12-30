# Changelog

All notable changes to microrti-dis-gateway are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project follows
[Semantic Versioning](https://semver.org/spec/v2.0.0.html). Its version is its own: it does not follow the
versions of MicroRTI, whose published crates it uses (`microrti-client` and `microrti-encoding`).

## [Unreleased]

## [0.2.0] - 2026-12-30

### Changed

- Built on the MicroRTI crates 0.8 (`microrti-client`, `microrti-encoding`), 0.8.3 for the binaries. The
  command line, the configuration file and what crosses the gateway stay the same. On Windows, a connection
  to the RTI is now tried again when the system has no local port to give (error 10055).
- **Breaking** for code that uses the crate as a library: `app::AmbassadorFactory`, `hla::Federate` and the
  other parts that show types of `microrti-client` now show those of its version 0.8.
- The gateway refuses to start in a federation on the RPR FOM 3.0 (SISO-STD-001.1-2025), which it does not
  support, and says so. It started with a warning about missing parts, because the names it needs are in both
  versions, and wrote values in the datatypes of version 2.0, the position among them, that a federate on
  version 3.0 cannot decode.
- When the gateway cannot start in a federation execution it has just created, because of its FOM, it destroys
  it. The next start, with other modules, no longer finds it.

### Added

- A test of the running gateway through the loss of its RTI and its replacement by another one.
- The README says how long the gateway tries to resume a lost session before it gives it up, and which
  versions of the MicroRTI server it was tried with.

## [0.1.1] - 2026-12-18

### Added

- Binaries on the GitHub releases for macOS (ARM and Intel), Windows (x86-64 and ARM) and Linux (x86-64
  and ARM64, glibc and static musl), with shell and PowerShell installers.

## [0.1.0] - 2026-12-18

### Added

- A gateway federate between a DIS network (IEEE 1278.1, versions 6 and 7; versions 4 and 5 tolerated) and
  a federation execution that uses the RPR FOM 2.0. Entity State and Entity State Update, Fire and
  Detonation, Transmitter, Signal and Receiver cross both ways (the RPR FOM modules are given at run time,
  not included). DIS objects silent too long leave the federation, federation entities get heartbeats on
  DIS with their positions extrapolated, and nothing comes back to the side it came from (fingerprints of
  the PDUs sent, ownership of every object). Datagrams are cut on their length fields (bundles, padding,
  wrong lengths of older simulators); PDU types not translated are counted and logged without disturbing
  the others. Configuration by a TOML file and the command line; `microrti-dis-gateway inject` sends DIS
  test traffic, `dump` shows the DIS traffic of an exercise. Its DIS codec is checked against open-dis-rust,
  an independent implementation, by the tests: the same fields and the same octets both ways, for every
  translated PDU type in DIS 6 and 7.
