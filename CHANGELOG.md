# Changelog

All notable changes to microrti-dis-gateway are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project follows
[Semantic Versioning](https://semver.org/spec/v2.0.0.html). Its version is its own: it does not follow the
versions of MicroRTI, whose published crates it uses (`microrti-client` and `microrti-encoding`).

## [Unreleased]

## [0.3.0] - 2026-12-31

### Added

- **The gateway runs on the RPR FOM 3.0** (SISO-STD-001.1-2025) as well as on 2.0, and takes the version from
  the federation each time it joins. Entities, fire, detonations and radios cross both ways.
  - One attribute for each field of the appearance and of the capabilities, the live, virtual or constructive
    indicator, the other parameters of dead reckoning, separations, entity types and associations beside the
    articulated and attached parts.
  - By the PDU status of DIS 7: `ExpendableFire`, `ExpendableBurst` and `Explosion` beside `WeaponFire` and
    `MunitionDetonation`.
  - Radios: the radio attached indicator, more modulation parameters and the High Fidelity HAVE QUICK
    records.
  - Loops: what a federate of a gateway type produces never goes to DIS (`translate.gateway_federate_types`),
    and nothing of a federate goes to DIS before the Management Object Model has said its type.
  - Dates: the hour of each simulator is chosen as the RPR FOM 3.0 wants a date, and DIS gives only the time
    past the hour.
  - `hla.variable_parameters`: how the articulated parts are written, on which the standard contradicts
    itself. The gateway reads four forms whatever this setting is.
  - What has no place in the RPR FOM 3.0 is counted and logged once; the README lists it.
- Statistics: entities without an object class, hours chosen again, what was not carried, names without a DIS
  identifier, what was held for a producer of unknown type and dropped. On the RPR FOM 3.0, the values of
  federation objects that cannot be read are counted too.
- `rpr::v3`: the names, the datatypes and the user-supplied tag of the RPR FOM 3.0. `dis::timestamp`: the
  dates of the RPR FOM 3.0 and the way back.

### Changed

- The gateway no longer refuses a federation on the RPR FOM 3.0. On the RPR FOM 2.0 what goes to the
  federation and to DIS is the same as in 0.2.0, octet for octet.
- **Breaking** for code that uses the crate as a library: names depend on the version of the RPR FOM
  (`rpr::RprVersion`). `ObjectClass::all(version)` and `InteractionClass::all(version)` replace the constants
  `ALL`; `InteractionClass::name`, `InteractionClass::parameters`, `names::attributes_of` and
  `hla::HandleTable::resolve` take a version. `Bridge::hla_connected` takes the version too, and
  `mapping::entity_update_attributes` is gone: the core applies an Entity State Update to the last Entity
  State. `hla::JoinOptions` has a new field, `gateway_federate_types`, and the configuration two new keys.

## [0.2.1] - 2026-12-30

### Fixed

- The gateway kept a federation waiting for ever at its synchronization points and at its saves, because it
  answered neither. It now achieves every synchronization point as soon as it is announced, those pending
  when it joins or joins again included. It declines federation saves and restorations, since it keeps no
  state to go back to: they fail at once, instead of never ending. **A federation with the gateway in it
  cannot be saved**: stop the gateway first.
- What DIS sent during a federation save was lost, with a warning for the first ten services refused. It now
  waits, and reaches the federation when the save is over.
- A gateway started during a save or a restoration stopped with an error, because nobody can join meanwhile.
  It now waits for the end.
- After a restoration, whose failure leaves the state of the federates undefined, the gateway leaves the
  federation and joins it again, registering every live DIS object.

### Added

- The line of statistics also counts the synchronization points achieved, the saves and restorations declined,
  the joins and commands kept back meanwhile, the interactions dropped and the services that failed. For code
  that uses the crate as a library: `hla::FederateCounters`, given to `app::Gateway::start_counting` or
  `hla::Federate::start_counting`, reads them at any time.
- The README names two more limits: entity types without a class of their own, and the Fire and Detonation PDUs
  of DIS 7 about something other than a munition.

## [0.2.0] - 2026-12-30

### Changed

- Built on the MicroRTI crates 0.8 (`microrti-client`, `microrti-encoding`), 0.8.4 for the binaries. The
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
