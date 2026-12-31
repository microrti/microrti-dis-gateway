# microrti-dis-gateway

A gateway federate between a DIS network (IEEE 1278.1: version 7, version 6, and the older versions 4 and 5
tolerated) and an HLA 4 federation execution that uses the RPR FOM 2.0 or 3.0. One binary,
`microrti-dis-gateway`, with the tools to try it: `inject` sends DIS test traffic, `dump` shows the DIS
traffic of an exercise.

Part of [MicroRTI](https://microrti.org), an open-source implementation of HLA 4 (IEEE Std 1516-2025,
1516.1-2025 and 1516.2-2025) in Rust, and built on its published crates, 0.8 for this version; the gateway
has its own versions. It speaks the standard Federate Protocol, and was tried with the `microrti` servers
0.7.3 and 0.8.4 on the RPR FOM 2.0, and with 0.8.4 on the RPR FOM 3.0.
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
# edit [hla] fom_modules: the RPR FOM modules, 2.0 or 3.0 (see "The RPR FOM modules" below)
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

The classes below are those of the RPR FOM 2.0. "The RPR FOM 3.0" below says what differs on 3.0.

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

What the RPR FOM 2.0 cannot carry does not cross on 2.0: the dead reckoning "other parameters", appearance bits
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
| `rpr` | names, datatypes and encodings of the RPR FOM 2.0 and 3.0, typed views of entities, weapons, radios | `microrti-encoding` |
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

## The RPR FOM 3.0

The gateway takes the version from the federation, each time it joins: 3.0 when the federation has a name that
only 3.0 has (the interaction class `Fire.WeaponFire`, or the attribute `VariableParametersArray` of
`PhysicalEntity`), else 2.0. Give it the modules of one version only.

On 3.0 the gateway carries more than on 2.0:

* one attribute for each field of the appearance and of the capabilities;
* the live, virtual or constructive (LVC) indicator of an entity, and the other parameters of dead reckoning;
* separations, entity types and associations beside articulated and attached parts, in
  `VariableParametersArray`;
* by the PDU status of DIS 7, `ExpendableFire`, `ExpendableBurst` and `Explosion` beside `WeaponFire` and
  `MunitionDetonation`;
* for radios, the radio attached indicator, more modulation parameters and the High Fidelity HAVE QUICK
  records.

An entity is registered in the leaf class of its type, and only there. An entity type without a class (kind 0
"other", and the kinds DIS does not define) is not registered: it is counted, and the first of each kind is
logged.

### Dates

RPR FOM 3.0 dates values in microseconds since 1970, where DIS gives the time past the hour. The gateway
chooses the hour simulator by simulator (site and application): the nearest to its own clock at the first PDU,
then the hour that keeps the same distance between the two clocks, so that the time between two PDUs stays
right. It chooses again when the two clocks drift more than 45 minutes apart, and counts it ("hours chosen
again"). A simulator with relative timestamps may then be dated up to half an hour away from the truth.

### Names

An entity named by an event before it is known to the gateway is written `dis.<site>.<application>.<entity>`,
and comes back to the same identifier. An event whose emitter is its simulation itself is written
`dis.<site>.<application>.0`: this name designates no object. A name of another form, that no object bears,
becomes "no entity" on DIS, and is counted.

### No loops

The user-supplied tag of 3.0 has no room for the mark `/DIS`. The gateway uses the federate type of the
producer instead: what a federate of a gateway type produces never goes to DIS. The type of this gateway
(`hla.federate_type`) is one; `translate.gateway_federate_types` lists the others, `microrti-dis-gateway` by
default. A gateway that joins with a type outside the list is not recognized: its DIS entities would be sent
to DIS again.

The type of a federate comes from the Management Object Model. Until it is known, nothing of that federate
goes to DIS. Its attribute values wait, the latest of each winning; its interactions wait 5 seconds, at most
256 of them. What is dropped is counted ("held for an unknown producer and dropped").

With `translate.relay_other_gateways = true`, what gateways bring is sent on: run exactly one gateway per DIS
network then. Two on the same network loop.

### What does not cross on 3.0

A value with no place in the RPR FOM 3.0 is dropped, or changed. Except where said, it is counted ("not
carried") and logged once.

| Lost or changed, DIS to 3.0 (and back) | Why |
| --- | --- |
| The PDU status of an Entity State except the LVC indicator (not counted) | 3.0 has a place for that one only (`PhysicalEntity.LVCIndicator`) |
| Fields that the dead reckoning algorithm does not use (not counted) | `SpatialVariantStruct` has one alternative for each algorithm |
| Dead reckoning algorithms 0 and 10 to 255, sent as 2 | no alternative in `SpatialVariantStruct` |
| Other dead reckoning parameters of type 3 to 255 | alternatives 0, 1 and 2 only |
| Variable parameters of type 5 to 255, and their padding | `VariableParameterVariantStruct` has 0 to 4 |
| `EnvironmentalEntity`: force, marking, second type, parts, LVC indicator, appearance bits, capabilities | the class does not derive from `PhysicalEntity` (SISO-STD-001-2025, 7.8.1.1) |
| LVC indicator of a fire or a detonation | no parameter in `Fire` or `Detonation` |
| The exploding entity of an explosion (the target goes first) | `Explosion` has one `ExplodedObjectIdentifier` |
| Detonation type indicator 3, sent as a munition | no class |
| Non-zero padding of expendable and explosion descriptors (not counted) | no field |
| In DIS 6 output, the material and force of an explosion | DIS 6 has no PDU status to say it |
| Appearance bits without an attribute (not counted), and those of `Radio` (no appearance attribute) | tables 6 to 19 of SISO-STD-001-2025 |
| Capability bits without an attribute (not counted) | the same tables |
| LVC indicator of transmitters, receivers and signals | `LVCIndicator` is on `PhysicalEntity` only |
| Radio attached indicator 3, sent as 0 | the enumeration stops at 2 |
| Spread spectrum bits other than frequency hopping, pseudo noise, time hopping | three booleans |
| Detail of a major modulation of 9 or more | no alternative in `RFModulationTypeVariantStruct` |
| Antenna patterns other than omnidirectional and beam | two alternatives |
| Modulation parameters of radio systems without an alternative, and reserved octets | alternatives for systems 1 to 4 and 6 |
| Variable transmitter parameters other than High Fidelity HAVE QUICK (type 3000), and that type in DIS 6 | one attribute, `HighFidelityHAVEQUICKData`; DIS 6 has no variable records |
| Fields of a signal that its class does not have | the interaction classes differ |
| A sample count above 65535, cut | a 16-bit field in DIS |
| Audio of a stream tag that several radios have and none says it transmits | the tag says nothing while nobody transmits (SISO-STD-001-2025, 7.10.1.1) |

A radio net number above 10 bits, or an audio encoding type above 14 bits, from a federate, is cut without a
count. The radio attached indicator of the PDU status is not sent in DIS 6, which has no status (not
counted).

Choices the standard does not settle:

* A High Fidelity HAVE QUICK record and a CCTT SINCGARS record are laid out as annex C of IEEE 1278.1 gives
  them for DIS 7, read from a draft (P1278.1/D16). Older versions of DIS keep the older layout of CCTT SINCGARS.
* The standard contradicts itself on where articulated parts, attached parts and associations have their
  length. `hla.variable_parameters = "literal"` (the default) writes it right after the record type;
  `"aligned"` writes it on a multiple of 4 octets. The gateway reads both, and two more forms.
* A variant alternative of no data (`RPRnoData`) is still followed by the padding that the largest
  alternative needs (IEEE 1516.2-2025, 4.14.10.2), as the `microrti` server requires. A program that leaves it
  out writes shorter values, which the gateway counts as unreadable and does not send.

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
4. on the RPR FOM 2.0 (for 3.0, see above), everything a gateway brings from DIS into the federation carries a mark in its user-supplied tag, after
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
  cannot be reached, or a FOM without the RPR classes, stops the gateway with an error.
* A late joiner that asks for the values of the gateway's objects (Request Attribute Value Update) gets them.
* The gateway achieves every synchronization point as soon as it is announced, those already pending when it
  joins included: it has nothing to prepare, and keeps no federation waiting.
* On the RPR FOM 3.0, the gateway can publish as soon as it joins. It does not wait for `StartResumeR`,
  so it cannot take part in the initialization sequence of SISO-STD-001-2025, annex B, B.4.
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
interactions, timeouts, heartbeats, values that cannot be read, and the commands waiting for the RTI; on the
RPR FOM 3.0, the entities without a class, the hours chosen again, what was not carried and the names without
a DIS identifier; then, about the RTI, the
synchronization points achieved, the saves and restorations declined, the commands kept back by a save and
carried out after it, the interactions dropped and the services that failed. `dump` shows what is on the wire.
The objects the gateway registers are named `dis.<site>.<application>.<entity>` (`.tx<n>` and `.rx<n>` for
radios), which `microrti-cli federation objects` shows.

## The RPR FOM modules

The RPR FOM is a SISO product (SISO-STD-001.1-2015 for version 2.0, SISO-STD-001.1-2025 for version 3.0), not
part of this crate: give the gateway its modules (`hla.fom_modules`, files or URLs). The gateway checks that
the federation has the classes it needs and says which parts are missing. When it cannot start in a federation
execution it has just created because of its FOM, it destroys it. `microrti-dis-gateway test-fom` prints a
module with the same class, attribute and parameter names as 2.0 and every value typed `HLAopaqueData`, for
trying the gateway without the RPR FOM; federates that use the real RPR FOM cannot share a federation with it.

## Tests

```sh
cargo test
MICRORTI_RPR_FOM_DIR=/path/to/RPR-FOM-v2.0 MICRORTI_RPR_FOM_3_DIR=/path/to/RPR-FOM-v3.0 \
    cargo test --test integration rpr_fom:: -- --ignored
```

The first runs the unit tests and the integration tests: binary round trips of every translated PDU in DIS 6
and 7 and their comparison with open-dis-rust, the core alone (anti-echo, timeouts, heartbeats, loss and
return of the federation), the values of the RPR FOM 3.0 against values computed by a separate program, and
the running gateway against an RTI in the test process and against the `microrti` server, with a DIS peer on
the loopback interface. The second, local, checks every datatype the gateway encodes against the real RPR FOM
modules of both versions and runs the gateway on them.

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
* **The RPR FOM modules**, 2.0 and 3.0: a local test (see above) checks every datatype the gateway encodes
  against their XML and runs the gateway on them; the `microrti` server decodes what the gateway writes (on
  3.0, all but `VariableParametersArray`, which it shows as octets).
* **Trials** with federates in Rust, Python, Java and C++ and two gateways, on the RPR FOM 2.0 and 3.0:
  entities, fire, detonations and radios cross from one DIS network to the other through the federation,
  nothing comes back, timeouts and heartbeats behave. With a gateway in it, a federation passes its synchronization points at once, and a save
  requested by another federate fails at once, what DIS sent meanwhile arriving after it.

* **RPR FOM 3.0**: a Python federate reads the values by hand from SISO-STD-001-2025; the values of a trial
  are also decoded by the public decoder of SimWeaver Junction (BSD-3-Clause). Two differences: written back,
  its values have no padding after an alternative of no data, and it misreads some values of
  `VariableParametersArray` in the literal form (it reads the aligned one).

Not verified yet:

* the DIS to RPR mapping against SISO's guidance for the RPR FOM 2.0 (the GRIM) and IEEE 1278.1 clause by
  clause, which would also settle the body-axis dead reckoning question below;
* on the RPR FOM 3.0, the text of IEEE 1278.1-2012 and IEEE 1278.1a-1998 (a public draft, P1278.1/D16, was
  used for the layouts of the radio records), and the agreement with commercial RPR FOM 3.0 tools;
* traffic captured from real older simulators: the legacy layer is tested with the faults `inject --legacy`
  reproduces.

## Limits

* Simulation management (Start/Resume, Stop/Freeze, Create and Remove Entity...), collisions,
  emissions, designators, IFF, aggregates and the other PDU families are not translated yet.
* For dead reckoning algorithms 6 to 9, the RPR FOM version affects the positions sent in DIS heartbeats.
  On 2.0 the gateway takes velocity in world axes and converts acceleration to world axes using the
  initial orientation. On 3.0 it takes both in body axes and follows those axes as the entity turns.
  The interpretation for each DIS version still needs checking against IEEE 1278.1, annex E.
* No HLA time management: DIS is real time, and so is the gateway.
* No federation save or restoration (see "Life cycle").
* On the RPR FOM 2.0, an entity the gateway has no leaf class for is registered in a class above: `Platform` for a platform
  outside the domains land, air, surface, subsurface and space, `PhysicalEntity` for the kinds "other" and
  "environmental" and the unknown ones. The RPR FOM 2.0 marks these two classes as subscribed to only.
* On the RPR FOM 2.0, the PDU status of DIS 7 is not read. It says whether a Fire or a Detonation is about a munition, an
  expendable (chaff, flare) or another explosion: all of them reach the federation as `WeaponFire` and
  `MunitionDetonation`, the RPR FOM 2.0 having no class for the others.
* IPv4 only on the DIS side.
