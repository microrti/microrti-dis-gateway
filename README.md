# microrti-dis-gateway

A gateway federate between a DIS network (IEEE 1278.1: version 7, version 6, and the older versions 4 and 5
tolerated) and an HLA 4 federation execution that uses the RPR FOM 2.0. One binary, `microrti-dis-gateway`,
with the tools to try it: `inject` sends DIS test traffic, `dump` shows the DIS traffic of an exercise.

Part of [MicroRTI](https://microrti.org), an open-source implementation of HLA 4 (IEEE Std 1516-2025,
1516.1-2025 and 1516.2-2025) in Rust, and built on its published crates, 0.8 for this version; the gateway
has its own versions. It speaks the standard Federate Protocol, and was tried with the `microrti` servers
0.7.3 and 0.8.4.
Licensed under Apache-2.0.

## Install

Binaries for macOS, Windows and Linux, on x86-64 and ARM, are on the
[releases page](https://github.com/microrti/microrti-dis-gateway/releases). The installers choose the one
for your system and put `microrti-dis-gateway` where `cargo install` would:

```sh
# macOS and Linux
curl --proto '=https' --tlsv1.2 -fsSL https://github.com/microrti/microrti-dis-gateway/releases/latest/download/microrti-dis-gateway-installer.sh | sh
```

```powershell
# Windows
powershell -ExecutionPolicy Bypass -Command "irm https://github.com/microrti/microrti-dis-gateway/releases/latest/download/microrti-dis-gateway-installer.ps1 | iex"
```

With Rust 1.88 or later: `cargo install microrti-dis-gateway`. The RTI, `microrti`, installs the same way
([installing MicroRTI](https://microrti.org/docs/start/install/)).

## Quick start

```sh
microrti --listen tcp://127.0.0.1:15164                     # an RTI
microrti-dis-gateway example-config > gateway.toml          # every key, with its default
# edit [hla] fom_modules: the RPR FOM 2.0 modules (see "The RPR FOM modules" below)
microrti-dis-gateway run --config gateway.toml
microrti-dis-gateway inject --to 127.0.0.1:3000             # DIS test traffic for 10 seconds
```

`microrti-dis-gateway dump --port 3000` prints one line per PDU heard on a port. Run it before `inject` and
while the gateway is stopped, or on another computer of the exercise: on one computer, a datagram sent to one
address goes to one program only, and the gateway takes it.

`run` reads the configuration file, then its command line options override it (`--rti`, `--federation`,
`--fom`, `--exercise`, `--port`, `--multicast GROUP`, `--broadcast ADDRESS`, `--unicast HOST:PORT`,
`--output-version 6|7`...). `check-config` prints the configuration as the gateway would use it. The
password of an RTI that requires one comes from `MICRORTI_PASSWORD`. Ctrl-C (or SIGTERM) stops the gateway
cleanly: the federation's entities are deactivated on DIS, the gateway resigns and its objects leave the
federation.

## What crosses the gateway

| DIS | RPR FOM 2.0 | Both ways |
| --- | --- | --- |
| Entity State | `BaseEntity.PhysicalEntity` and the subclass of the entity type (`GroundVehicle`, `Aircraft`, `SurfaceVessel`, `SubmersibleVessel`, `Spacecraft`, `Munition`, `Human`, `NonHuman`, `CulturalFeature`, `Supplies`, `Radio`, `Expendables`, `Sensor`) | yes |
| Entity State Update (DIS 7) | updates of a known entity | DIS to HLA |
| Fire | `WeaponFire` | yes |
| Detonation | `MunitionDetonation` | yes |
| Transmitter | `EmbeddedSystem.RadioTransmitter` | yes |
| Signal | `RadioSignal`: `EncodedAudioRadioSignal`, `RawBinaryRadioSignal`, `ApplicationSpecificRadioSignal`, `DatabaseIndexRadioSignal` | yes |
| Receiver | `EmbeddedSystem.RadioReceiver` | yes |

Entity attributes: identifier, type, alternate type, force, marking, `Spatial` (location, orientation,
velocity, acceleration, angular velocity, frozen, by dead reckoning algorithm), articulated and attached
parts, and the appearance and capabilities split into the RPR attributes (damage, smoke, flames, trailing
effects, hatch, lights, power plant, concealment, camouflage, stance, weapons, compliance...) by the
appearance layout of the entity's kind and domain (SISO-REF-010).

Every other PDU type is passed over without disturbing the PDUs around it: counted, its first occurrence
logged with the sender, the version and the first octets, so that a rare PDU can be studied later.

What the RPR FOM 2.0 cannot carry does not cross: the dead reckoning "other parameters", appearance bits
without an attribute (an aircraft's landing gear, for example), capabilities above bit 3, variable
parameter records other than articulated and attached parts, a transmitter's modulation parameters, spread
spectrum details and antenna patterns other than omnidirectional and beam, the DIS 7 variable transmitter
parameters. Dead reckoning algorithms the RPR FOM 2.0 lacks (0 "other", 10 and above) are carried as
algorithm 2 (constant velocity in world axes). The DIS timestamp travels in the user-supplied tag as eight
hexadecimal digits, as the RPR FOM asks, followed by the gateway mark `/DIS` (see below).

## How it is built

```text
UDP datagram -> dis::frame (cut on length fields) -> dis::pdu (decode) -> dis::mapping -> rpr views -> octets -> microrti-client
microrti-client -> octets -> rpr views -> dis::mapping -> dis::pdu (encode) -> UDP datagram
```

| Module | Role | Depends on |
| --- | --- | --- |
| `geo` | WGS 84 and ECEF, DIS Euler angles and local heading/pitch/roll, dead reckoning | nothing |
| `rpr` | names, datatypes and encodings of the RPR FOM 2.0, typed views of entities, weapons, radios | `microrti-encoding` |
| `dis` | the wire format, the legacy layer, appearance layouts, DIS to RPR and back | `rpr`, `geo` |
| `bridge` | the core: ownership, anti-echo, timeouts, heartbeats; no input or output of its own | `dis`, `rpr`, `geo` |
| `hla` | the federate: connection, handles, publication, callbacks, a worker for the services | `microrti-client`, `rpr` |
| `net`, `app`, `config`, `tools` | the UDP socket, the tokio loop, the configuration, `inject` and `dump` | all |

`geo` and `rpr` know nothing of DIS: a gateway for ADS-B, AIS, MAVLink or CIGI builds the same RPR views
from its own messages. The DIS codec is the gateway's own: it keeps every field as it came (appearance,
capabilities, marking octets, dead reckoning parameters, unknown enumerations), never panics on what the
network sends, and cuts datagrams on the length fields only. It is checked against two independent DIS
implementations (see "Validation" below): the PDUs of each translated type, in DIS 6 and 7, are the same
fields and the same octets both ways.

## No loops

Every object belongs to one side: an object heard first on DIS is registered in the federation by the
gateway; an object discovered in the federation is sent to DIS. Four layers keep anything from coming back:

1. each PDU sent is remembered by a fingerprint of its octets for `timing.echo_window`; the same octets
   coming back (multicast loopback, broadcast heard by its sender) are dropped;
2. a DIS PDU about a federation object (its entity, its transmitter, a fire it made) is dropped whatever its
   octets: a late echo, or another simulator using the same identifier;
3. a federation object whose DIS identifier is used by another object is not sent to DIS (a conflict,
   logged, settled as soon as the other one leaves), and interactions about DIS objects are not sent back
   to DIS. The gateway drops any callback produced by itself, whatever the RTI does;
4. everything a gateway brings from DIS into the federation carries a mark in its user-supplied tag, after
   the timestamp (`/DIS`): another gateway does not send it to DIS. Several gateways on the same DIS
   network therefore cannot loop; they still each bring the DIS entities into the federation, which sees
   them more than once: run one gateway per DIS network. To relay between DIS sites through the
   federation, each gateway serving a DIS network of its own, set `translate.relay_other_gateways = true`.

## Life cycle

* A DIS entity silent for `timing.entity_timeout` (12 s, DIS 7's 2.4 heartbeats of 5 s) is deleted from the
  federation; transmitters and receivers after `timing.radio_timeout`. An Entity State whose appearance says
  "deactivated" deletes the entity at once.
* A federation entity is sent to DIS at each update and at least every `timing.heartbeat` (5 s), its
  position and orientation extrapolated by its dead reckoning algorithm; transmitters and receivers every
  `timing.radio_heartbeat` (2 s). When it is removed, a last Entity State says it is deactivated (a
  transmitter goes off).
* When the federation is lost, its entities are deactivated on DIS, and the gateway joins again after
  `hla.reconnect_interval`, registering every live DIS object again. A broken connection does not lose it at
  once: the federate library first tries to resume the session, for `FED_TIMEOUT_RECONNECT`, 600 seconds by
  default, or until an RTI that does not know the session answers. To give up sooner:
  `settings = ["FED_TIMEOUT_RECONNECT=30"]` in `[hla]`. At start-up, an RTI that
  cannot be reached, a FOM without the RPR classes or the RPR FOM 3.0 stops the gateway with an error.
* A late joiner that asks for the values of the gateway's objects (Request Attribute Value Update) gets them.
* The gateway achieves every synchronization point as soon as it is announced, those already pending when it
  joins included: it has nothing to prepare, and keeps no federation waiting.
* **A federation with the gateway in it cannot be saved or restored.** The gateway keeps no state to go back
  to, and says so: it answers that its save, or its restoration, failed. The federation is told at once that
  the save failed (Federation Not Saved) and goes on; without that answer it would wait for ever. To save a
  federation, stop the gateway first and start it again afterwards: it registers every live DIS object again.
* While a save lasts the RTI refuses updates, interactions and registrations. What DIS sends meanwhile
  waits and is carried out afterwards: the latest values of each entity, its interactions in order (at most
  10,000, the next ones are dropped and counted). A gateway that starts during a save or a restoration, when
  nobody can join, waits for the end.
* After a restoration, whose failure leaves the state of the federates undefined, the gateway leaves the
  federation and joins it again as if it had lost it (with `hla.reconnect = false` it stops with an error).

## Older simulators

The `dis::legacy` module keeps what older simulators get wrong away from the translation:

* versions 4 to 6: the header's padding is ignored whatever it holds (DIS 7 has the PDU status there);
* a length field that is 0, too short or too long in a PDU alone in its datagram: the datagram decides
  (`legacy.lenient_length`); zero padding between bundled PDUs is skipped (`legacy.realign_bundles`);
  trailing zeros at the end of a datagram are ignored;
* markings with octets after the NUL or unprintable characters are cleaned (`legacy.clean_marking`);
* per simulator, by site and application (`[[legacy.senders]]`): the appearance layout to assume whatever
  the entity type (simulators that fill every appearance as a land platform), a dead reckoning algorithm, a
  marking character set.

The PDUs sent are DIS 7 or DIS 6 (`dis.output_version`): DIS 6 has no PDU status, no variable transmitter
parameters, and DIS 7 Entity State Update PDUs are never sent.

## Observability

The log (`--log` or `RUST_LOG`) says what starts and stops, the first PDU of each type not translated,
conflicts, timeouts, and every `timing.stats_interval` a line of counters: PDUs in and out by type, echoes,
PDUs about federation objects, other exercises, malformed PDUs, datagram faults, registrations, updates,
interactions, timeouts, heartbeats, and the commands waiting for the RTI; then, about the RTI, the
synchronization points achieved, the saves and restorations declined, the commands kept back by a save and
carried out after it, the interactions dropped and the services that failed. `dump` shows what is on the wire.
The objects the gateway registers are named `dis.<site>.<application>.<entity>` (`.tx<n>` and `.rx<n>` for
radios), which `microrti-cli federation objects` shows.

## The RPR FOM modules

The RPR FOM is a SISO product (SISO-STD-001.1-2015 for version 2.0), not part of this crate: give the gateway
its modules (`hla.fom_modules`, files or URLs). The gateway checks that the federation has the classes it
needs and says which parts are missing. `microrti-dis-gateway test-fom` prints a module with the same class,
attribute and parameter names and every value typed `HLAopaqueData`, for trying the gateway without the RPR
FOM; federates that use the real RPR FOM cannot share a federation with it.

The RPR FOM 3.0 (SISO-STD-001.1-2025) is not supported: many of its names are those of version 2.0, with other
datatypes, so that the values of the gateway would be read wrong. The gateway recognizes it in the
federation (the interaction class `Fire.WeaponFire`, or the attribute `VariableParametersArray` of
`PhysicalEntity`), refuses to start with an error that says so, and leaves behind no federation execution of
its own.

## Tests

```sh
cargo test
MICRORTI_RPR_FOM_DIR=/path/to/RPR-FOM-v2.0 MICRORTI_RPR_FOM_3_DIR=/path/to/RPR-FOM-v3.0 \
    cargo test --test integration rpr_fom:: -- --ignored
```

The first runs the unit tests and the integration tests: binary round trips of every translated PDU in DIS 6
and 7 and their comparison with open-dis-rust, the core alone (anti-echo, timeouts, heartbeats, loss and
return of the federation), and the running gateway against an RTI in the test process and against the
`microrti` server, with a DIS peer on the loopback interface. The second, local, checks every datatype the
gateway encodes against the real RPR FOM 2.0 modules, runs the gateway on them, and checks that it refuses
those of version 3.0.

## Validation

What the gateway is checked against, apart from its own tests:

* **open-dis-rust 1.0** (BSD-2-Clause), an independent implementation of IEEE 1278.1-2012, is a test
  dependency: `cargo test` runs `tests/open_dis.rs`. Every PDU type the gateway translates, in DIS 6 and 7
  and with its variable parts (articulated and attached parts, modulation parameters, beam antenna pattern,
  variable transmitter parameters, signal padding), goes through both codecs both ways: what the gateway
  writes, open-dis-rust reads to the same fields and writes back to the same octets, and the other way
  round. open-dis-rust rejects enumeration values its tables lack, where the gateway keeps them: the tests
  use values both know.
* **dis-rs 0.15** (MIT), another independent implementation: the same comparison, run outside this
  repository because dis-rs needs Rust 1.91, gave the same octets both ways for the six types in DIS 6 and 7.
* **The RPR FOM 2.0 modules**: a local test (see above) checks every datatype the gateway encodes against
  their XML and runs the gateway on them; the server decodes what the gateway writes.
* **Trials** with federates in Rust, Python, Java and C++ and two gateways: entities, fire, detonations and
  radios cross from one DIS network to the other through the federation, nothing comes back, timeouts and
  heartbeats behave. With a gateway in it, a federation passes its synchronization points at once, and a save
  requested by another federate fails at once, what DIS sent meanwhile arriving after it.

Not verified yet:

* the DIS to RPR mapping against SISO's guidance for the RPR FOM 2.0 (the GRIM) and IEEE 1278.1 clause by
  clause, which would also settle the body-axis dead reckoning question below;
* traffic captured from real older simulators: the legacy layer is tested with the faults `inject --legacy`
  reproduces.

## Limits

* Simulation management (Start/Resume, Stop/Freeze, Create and Remove Entity...), collisions,
  emissions, designators, IFF, aggregates and the other PDU families are not translated yet.
* The body-axis dead reckoning algorithms (6 to 9) are extrapolated as their world-axis counterparts, with
  the body acceleration turned into world axes by the starting orientation, and the velocity taken in
  world axes; whether every version of DIS gives the velocity of these algorithms in world axes has not
  been checked against the standard.
* No HLA time management: DIS is real time, and so is the gateway.
* No federation save or restoration (see "Life cycle").
* An entity the gateway has no leaf class for is registered in a class above: `Platform` for a platform
  outside the domains land, air, surface, subsurface and space, `PhysicalEntity` for the kinds "other" and
  "environmental" and the unknown ones. The RPR FOM 2.0 marks these two classes as subscribed to only.
* The PDU status of DIS 7 is not read. It says whether a Fire or a Detonation is about a munition, an
  expendable (chaff, flare) or another explosion: all of them reach the federation as `WeaponFire` and
  `MunitionDetonation`, the RPR FOM 2.0 having no class for the others.
* IPv4 only on the DIS side.
