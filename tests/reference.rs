//! The core on the RPR FOM 2.0, octet for octet: what versions of the gateway do is compared with what version
//! 0.2.0 did. A difference is a change of what federations and DIS networks receive.
//!
//! A scenario is played on the core, always the same: PDUs of every kind go in, what comes out goes back in as
//! if another federate had sent it. Its recording has a line for each input (`in ...`), each output (`out ...`)
//! and each part (`# ...`); values are in hexadecimal, attributes and parameters in the order of their names.
//! The recordings of version 0.2.0 (commit e449ee3) are in `data/`:
//!
//! * `rpr-fom-2.0-digests.txt`: the main scenario, reduced to the beginning of a SHA-256 for each output, and
//!   one for the inputs of each part;
//! * `rpr-fom-2.0-sample.txt`: a short one in full, with every type of PDU both ways;
//! * `rpr-fom-2.0-turning.txt`: in full, the heartbeats of entities that turn (see [`nearly`]).
//!
//! To see the whole text of an output that differs, record the scenarios with both versions
//! (`write_the_recordings`, at the end) and compare the files.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::net::SocketAddr;
use std::time::{Duration, Instant, SystemTime};

use sha2::{Digest, Sha256};

use microrti_client::{Bytes, ObjectInstanceHandle};
use microrti_dis_gateway::bridge::{Bridge, BridgeConfig, HlaCommand, HlaEvent, Moment, ObjectKey, Output};
use microrti_dis_gateway::dis::frame::PduHeader;
use microrti_dis_gateway::dis::pdu::{
    Body, DeadReckoningParameters, Detonation, EntityState, EntityStateUpdate, Fire, Marking, ModulationType,
    RadioType, Receiver, Signal, Transmitter, encode,
};
use microrti_dis_gateway::dis::wire::{
    ArticulatedPart, AttachedPart, EntityId, EntityType, MunitionDescriptor, Orientation, VariableParameter,
    Vec3f32, Vec3f64,
};
use microrti_dis_gateway::rpr::RprVersion::V2;
use microrti_dis_gateway::rpr::names::attributes_of;
use microrti_dis_gateway::rpr::{
    AttributeName, AttributeValues, InteractionClass, ObjectClass, ParameterValues,
};

fn hex(octets: &[u8]) -> String {
    octets.iter().fold(String::new(), |mut text, octet| {
        let _ = write!(text, "{octet:02x}");
        text
    })
}

fn octets(hex: &str) -> Vec<u8> {
    assert!(hex.len().is_multiple_of(2), "{hex}");
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hexadecimal"))
        .collect()
}

fn object_class(name: &str) -> ObjectClass {
    *ObjectClass::all(V2).iter().find(|class| class.short_name() == name).expect(name)
}

fn interaction_class(name: &str) -> InteractionClass {
    *InteractionClass::all(V2).iter().find(|class| class.short_name() == name).expect(name)
}

fn attribute(class: ObjectClass, name: &str) -> AttributeName {
    attributes_of(V2, class).into_iter().find(|attribute| attribute.name == name).expect(name)
}

/// `Name=hex` for each value, in the order of the names.
fn list<'a>(values: impl Iterator<Item = (&'static str, &'a Bytes)>) -> String {
    let mut parts: Vec<String> = values.map(|(name, value)| format!("{name}={}", hex(value))).collect();
    parts.sort();
    parts.join(" ")
}

fn attributes(values: &AttributeValues) -> String {
    list(values.iter().map(|(name, value)| (name.name, value)))
}

fn written(output: &Output) -> String {
    let text = match output {
        Output::Dis(pdu) => format!("out dis {}", hex(pdu)),
        Output::Hla(HlaCommand::Register { key, class, name, values, tag }) => {
            format!(
                "out register {} {} {name} tag={} {}",
                key.0,
                class.short_name(),
                hex(tag),
                attributes(values)
            )
        }
        Output::Hla(HlaCommand::Update { key, values, tag }) => {
            format!("out update {} tag={} {}", key.0, hex(tag), attributes(values))
        }
        Output::Hla(HlaCommand::Delete { key }) => format!("out delete {}", key.0),
        Output::Hla(HlaCommand::Send { class, values, tag }) => {
            let name = class.short_name();
            let values = list(values.iter().map(|(name, value)| (*name, value)));
            format!("out send {name} tag={} {values}", hex(tag))
        }
        Output::Hla(HlaCommand::RequestUpdate { object, class }) => {
            format!("out request {} {}", hex(object.as_bytes()), class.short_name())
        }
    };
    text.trim_end().to_owned()
}

/// The core under the scenario.
struct Player {
    bridge: Bridge,
    start: Moment,
    at: Moment,
}

impl Default for Player {
    fn default() -> Self {
        // A whole hour and some minutes: the timestamps of DIS count from the hour.
        let wall = SystemTime::UNIX_EPOCH + Duration::from_secs(1_798_000_000);
        let start = Moment { now: Instant::now(), wall };
        Player { bridge: Bridge::new(BridgeConfig::default()), start, at: start }
    }
}

impl Player {
    /// Plays an input line; the outputs of the core.
    fn play(&mut self, input: &str) -> Vec<String> {
        let words: Vec<&str> = input.split(' ').collect();
        let object = |text: &str| ObjectInstanceHandle::from_encoded(octets(text));
        let tag = |text: &str| Bytes::from(octets(text.strip_prefix("tag=").expect("a tag")));
        let value = |text: &str| {
            let (name, value) = text.split_once('=').expect("Name=value");
            (name.to_owned(), Bytes::from(octets(value)))
        };
        match words[1..] {
            ["core", version, absolute, relay] => {
                let mut config = BridgeConfig {
                    output_version: version.parse().expect("a DIS version"),
                    absolute_timestamps: absolute == "absolute",
                    ..BridgeConfig::default()
                };
                config.translate.relay_other_gateways = relay == "relay";
                self.bridge = Bridge::new(config);
                self.at = self.start;
            }
            ["at", milliseconds] => {
                self.at = self.start.after(Duration::from_millis(milliseconds.parse().expect("a time")));
            }
            ["connected"] => self.bridge.hla_connected(V2, self.at),
            ["lost"] => self.bridge.hla_lost(self.at),
            ["shutdown"] => self.bridge.shutdown(self.at),
            ["tick"] => self.bridge.on_tick(self.at),
            ["dis", datagram] => {
                let source: SocketAddr = "192.0.2.1:3000".parse().expect("an address");
                self.bridge.on_datagram(&octets(datagram), source, self.at);
            }
            ["registered", key, handle, name] => {
                let key = ObjectKey(key.parse().expect("a key"));
                self.hla(HlaEvent::Registered { key, object: object(handle), name: name.to_owned() });
            }
            ["discovered", handle, class, name] => self.hla(HlaEvent::Discovered {
                object: object(handle),
                class: object_class(class),
                name: name.to_owned(),
            }),
            ["reflected", handle, class, with, ref values @ ..] => {
                let class = object_class(class);
                let values = values.iter().map(|text| {
                    let (name, value) = value(text);
                    (attribute(class, &name), value)
                });
                let values = values.collect();
                self.hla(HlaEvent::Reflected { object: object(handle), values, tag: tag(with) });
            }
            ["removed", handle] => self.hla(HlaEvent::Removed { object: object(handle) }),
            ["received", class, with, ref values @ ..] => {
                let class = interaction_class(class);
                let values: ParameterValues = values
                    .iter()
                    .map(|text| {
                        let (name, value) = value(text);
                        let known = class.parameters(V2).iter().find(|known| **known == name);
                        (*known.expect("a parameter"), value)
                    })
                    .collect();
                self.hla(HlaEvent::Received { class, values, tag: tag(with) });
            }
            ["provide", handle, class, ref names @ ..] => {
                let class = object_class(class);
                let attributes = names.iter().map(|name| attribute(class, name)).collect();
                self.hla(HlaEvent::ProvideUpdate { object: object(handle), attributes });
            }
            _ => panic!("not an input: {input}"),
        }
        self.bridge.drain().iter().map(written).collect()
    }

    fn hla(&mut self, event: HlaEvent) {
        self.bridge.on_hla(event, self.at);
    }

    /// The counters of the core.
    fn counters(&self) -> String {
        let s = self.bridge.stats();
        format!(
            "out counters in={:?} out={:?} echoes={} owned={} conflicts={} gateways={} malformed={} registered={} \
             timed_out={} deactivated={} updates={} sent={} discovered={} removed={} received={} unreadable={} \
             heartbeats={}",
            s.pdus_in,
            s.pdus_out,
            s.echoes,
            s.owned_by_federation,
            s.conflicts,
            s.from_other_gateways,
            s.malformed,
            s.registered,
            s.timed_out,
            s.deactivated,
            s.updates,
            s.interactions_out,
            s.discovered,
            s.removed,
            s.interactions_in,
            s.unreadable_values,
            s.heartbeats
        )
    }
}

/// Reproducible numbers (SplitMix64).
pub struct Numbers(pub u64);

impl Numbers {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit
    }

    fn one_of<T: Copy>(&mut self, values: &[T]) -> T {
        values[self.below(values.len() as u64) as usize]
    }

    /// Between -`scale` and `scale`.
    fn float(&mut self, scale: f32) -> f32 {
        ((self.below(2_000_001) as f32) / 1_000_000.0 - 1.0) * scale
    }

    fn vector(&mut self, scale: f32) -> Vec3f32 {
        Vec3f32::new(self.float(scale), self.float(scale), self.float(scale))
    }

    fn octets(&mut self, count: usize) -> Vec<u8> {
        (0..count).map(|_| self.next() as u8).collect()
    }

    fn fifteen_octets(&mut self) -> [u8; 15] {
        let mut octets = [0; 15];
        octets.copy_from_slice(&self.octets(15));
        octets
    }

    fn entity_type(&mut self, kind: u8, domain: u8, category: u8) -> EntityType {
        EntityType {
            kind,
            domain,
            country: self.below(300) as u16,
            category,
            subcategory: self.next() as u8,
            specific: self.next() as u8,
            extra: self.next() as u8,
        }
    }

    fn variable_parameter(&mut self, number: u32) -> VariableParameter {
        match self.below(4) {
            0 | 1 => VariableParameter::from_articulated(ArticulatedPart {
                change: self.next() as u8,
                attached_to: self.below(5) as u16,
                parameter_type: self.one_of(&[4096, 4416, 5376, 1024 + 32 * number])
                    + 1
                    + self.below(15) as u32,
                value: self.float(3.0),
            }),
            2 => VariableParameter::from_attached(AttachedPart {
                detached: self.below(2) as u8,
                attached_to: 0,
                station: 1 + self.below(600) as u32,
                part_type: self.entity_type(2, 1, 1),
            }),
            _ => VariableParameter { record_type: 2 + self.below(3) as u8, data: self.fifteen_octets() },
        }
    }

    fn entity(&mut self, entity_id: EntityId, (kind, domain, category): Kind, algorithm: u8) -> EntityState {
        let mut marking = Marking { character_set: self.one_of(&[1, 1, 1, 2, 0]), octets: [0; 11] };
        let text: &[u8] = self.one_of(&[&b"TANK-01"[..], b"ELEVENCHARS", b"A\0junk!", b"", b"\xe9t\xe9"]);
        marking.octets[..text.len()].copy_from_slice(text);
        let mut near = |place: f64| place + f64::from(self.float(5000.0));
        let location = Vec3f64::new(near(4_006_740.0), near(-3_362_050.0), near(3_637_870.0));
        EntityState {
            entity_id,
            force_id: self.below(5) as u8,
            entity_type: self.entity_type(kind, domain, category),
            alternative_type: self.entity_type(kind, domain, category),
            velocity: self.vector(300.0),
            location,
            orientation: Orientation { psi: self.float(3.1), theta: self.float(1.5), phi: self.float(3.1) },
            appearance: self.appearance(),
            dead_reckoning: DeadReckoningParameters {
                algorithm,
                other: self.fifteen_octets(),
                acceleration: self.vector(9.0),
                angular_velocity: self.vector(0.5),
            },
            marking,
            capabilities: self.next() as u32,
            variable_parameters: (0..self.below(4) as u32).map(|n| self.variable_parameter(n)).collect(),
        }
    }

    /// Any appearance but deactivated.
    fn appearance(&mut self) -> u32 {
        self.next() as u32 & !DEACTIVATED
    }

    fn descriptor(&mut self) -> MunitionDescriptor {
        let kind = self.one_of(&[2, 2, 8]);
        MunitionDescriptor {
            munition_type: self.entity_type(kind, 1, 2),
            warhead: self.next() as u16,
            fuse: self.next() as u16,
            quantity: self.next() as u16,
            rate: self.next() as u16,
        }
    }

    fn fire(&mut self, number: u16) -> Fire {
        let ids = [
            EntityId::new(10, 1, 1 + number),
            EntityId::new(10, 1, 9),
            EntityId::new(77, 1, 1),
            EntityId::NONE,
        ];
        let id = |shift: u16| ids[usize::from((number + shift) % 4)];
        Fire {
            firing: id(0),
            target: id(1),
            munition: id(2),
            event: EntityId::new(10, 1, 100 + number),
            fire_mission_index: number.into(),
            location: Vec3f64::new(4e6, -3e6 + f64::from(number), 3e6),
            descriptor: self.descriptor(),
            velocity: self.vector(900.0),
            range: self.float(9000.0),
        }
    }

    fn detonation(&mut self, fire: &Fire) -> Detonation {
        Detonation {
            firing: fire.firing,
            target: fire.target,
            munition: fire.munition,
            event: fire.event,
            velocity: self.vector(800.0),
            location: fire.location,
            descriptor: self.descriptor(),
            relative_location: self.vector(3.0),
            result: self.below(32) as u8,
            variable_parameters: (0..self.below(4) as u32).map(|n| self.variable_parameter(n)).collect(),
        }
    }

    fn transmitter(&mut self, number: u16) -> Transmitter {
        let one_of_these = |values: &[u16]| values[usize::from(number) % values.len()];
        Transmitter {
            entity_id: EntityId::new(if number % 5 == 4 { 88 } else { 10 }, 1, 1 + number),
            radio_number: 1 + number % 3,
            radio_type: RadioType {
                kind: 7,
                domain: self.below(5) as u8,
                country: 225,
                category: self.below(9) as u8,
                nomenclature_version: self.below(4) as u8,
                nomenclature: self.next() as u16,
            },
            transmit_state: (number % 3) as u8,
            input_source: self.below(9) as u8,
            antenna_location: Vec3f64::new(4e6 + f64::from(number), -3e6, 3e6),
            relative_antenna_location: self.vector(4.0),
            antenna_pattern_type: one_of_these(&[0, 1, 2, 0]),
            frequency: 30_000_000 + self.below(400_000_000),
            bandwidth: 25_000.0 + self.float(5000.0),
            power: 30.0 + self.float(20.0),
            modulation: ModulationType {
                spread_spectrum: one_of_these(&[0, 1, 4, 0, 0x8001]),
                major: number % 9,
                detail: self.below(5) as u16,
                radio_system: self.below(9) as u16,
            },
            crypto_system: self.below(5) as u16,
            crypto_key: self.next() as u16,
            modulation_parameters: if number.is_multiple_of(4) { self.octets(16) } else { Vec::new() },
            antenna_pattern: if number % 4 == 1 { self.octets(40) } else { Vec::new() },
            variable_parameters: Vec::new(),
        }
    }

    /// `scheme`: encoded audio, raw binary, application specific, database index.
    fn signal(&mut self, of: &Transmitter, number: u16, scheme: u16) -> Signal {
        let length = 4 * (1 + self.below(6) as usize) - self.below(4) as usize;
        Signal {
            entity_id: of.entity_id,
            radio_number: of.radio_number,
            encoding_scheme: scheme << 14 | [1, 4, 100, 3][usize::from(number % 4)],
            tdl_type: self.below(3) as u16,
            sample_rate: 8000 + u32::from(number),
            data_length: (length * 8) as u16,
            samples: length as u16,
            data: self.octets(length),
        }
    }

    fn receiver(&mut self, of: &Transmitter, number: u16) -> Receiver {
        Receiver {
            entity_id: of.entity_id,
            radio_number: of.radio_number,
            receiver_state: number % 3,
            received_power: self.float(100.0),
            transmitter_entity_id: if number.is_multiple_of(2) {
                EntityId::new(10, 1, 2 + number)
            } else {
                EntityId::NONE
            },
            transmitter_radio_number: 1,
        }
    }
}

/// Entity kind, domain and category.
type Kind = (u8, u8, u8);

/// Every kind and every domain, those of no class of their own included.
const KINDS: [Kind; 20] = [
    (1, 1, 1),
    (1, 2, 1),
    (1, 3, 1),
    (1, 4, 1),
    (1, 5, 1),
    (1, 0, 1),
    (1, 6, 1),
    (2, 1, 1),
    (2, 2, 2),
    (2, 6, 1),
    (3, 1, 1),
    (3, 1, 200),
    (4, 1, 1),
    (5, 1, 1),
    (6, 1, 1),
    (7, 1, 1),
    (8, 2, 1),
    (9, 1, 1),
    (0, 0, 0),
    (10, 1, 1),
];

const TANK: Kind = (1, 1, 1);

/// Bit 21 of the appearance: the entity does not move.
const FROZEN: u32 = 1 << 21;
/// Bit 23 of the appearance: the entity leaves the exercise.
const DEACTIVATED: u32 = 1 << 23;

/// The dead reckoning algorithms, and two that are not.
const ALGORITHMS: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];

/// The algorithms whose extrapolation uses sines and cosines: a rotation, or an acceleration in the axes of the
/// body.
const TURNING: [u8; 5] = [3, 4, 7, 8, 9];

/// A recording being made.
struct Recorder {
    player: Player,
    lines: Vec<String>,
    time: u64,
    pdus: u32,
    handles: u32,
    /// The handle and the class of what the core registered.
    registered: Vec<(String, String)>,
}

/// An object as the core registers it, or an interaction as it sends it: the class, and the values.
type Made = (String, String);

impl Recorder {
    fn new() -> Self {
        Recorder {
            player: Player::default(),
            lines: Vec::new(),
            time: 0,
            pdus: 0,
            handles: 0,
            registered: Vec::new(),
        }
    }

    fn part(&mut self, text: &str) {
        self.lines.push(format!("# {text}"));
    }

    /// Plays an input; each registration gets its answer at once.
    fn input(&mut self, text: &str) -> Vec<String> {
        let line = format!("in {text}");
        let made = if text == "counters" { vec![self.player.counters()] } else { self.player.play(&line) };
        self.lines.push(line);
        self.lines.extend(made.iter().cloned());
        for output in &made {
            if let ["out", "register", key, class, name, ..] = output.split(' ').collect::<Vec<_>>()[..] {
                self.handles += 1;
                let handle = format!("{:08x}", 0x0100_0000 + self.handles);
                self.registered.push((handle.clone(), class.to_owned()));
                self.input(&format!("registered {key} {handle} {name}"));
            }
        }
        made
    }

    fn wait(&mut self, milliseconds: u64) {
        self.time += milliseconds;
        self.input(&format!("at {}", self.time));
    }

    /// A new core, with the federation there.
    fn core(&mut self, output: ToDis, relay: &str) {
        self.time = 0;
        self.registered.clear();
        self.input(&format!("core {} {} {relay}", output.version, output.timestamps));
        self.input("connected");
    }

    /// A PDU arrives; what the core registered and sent for it.
    fn dis(&mut self, body: &Body, version: u8) -> Vec<Made> {
        self.pdus += 1;
        let header = PduHeader {
            version,
            exercise: 1,
            pdu_type: body.pdu_type(),
            family: body.family(),
            timestamp: self.pdus.wrapping_mul(7919 * 1021),
            length: 0,
            status: 0,
        };
        let mut pdu = encode(&header, body).expect("a PDU");
        if version < 7 {
            // Padding, which nobody should read.
            pdu[10..12].copy_from_slice(&[0x5a, 0xa5]);
        }
        let made = self.input(&format!("dis {}", hex(&pdu)));
        let registered = made.iter().filter_map(|line| {
            let mut words = line.strip_prefix("out register ")?.splitn(5, ' ').skip(1);
            Some((words.next()?.to_owned(), words.nth(2)?.to_owned()))
        });
        let sent = made.iter().filter_map(|line| {
            let (class, values) = line.strip_prefix("out send ")?.split_once(' ')?;
            Some((class.to_owned(), values.to_owned()))
        });
        registered.chain(sent).collect()
    }
}

/// What the core sends to DIS: the version, and `relative` or `absolute` timestamps.
#[derive(Clone, Copy)]
struct ToDis {
    version: u8,
    timestamps: &'static str,
}

/// What the first half of a scenario put in the federation.
#[derive(Default)]
struct Federation {
    entities: Vec<Made>,
    radios: Vec<Made>,
    interactions: Vec<Made>,
}

/// Entities of every kind, heard by the gateway, which change, are updated, and some deactivated.
fn entities_from_dis(r: &mut Recorder, n: &mut Numbers, rounds: u16, federation: &mut Federation) {
    for round in 0..rounds {
        for (index, kind) in KINDS.into_iter().enumerate() {
            let entity_id = EntityId::new(10, 1 + round, 1 + index as u16);
            let turn = index + usize::from(round);
            let version = [7, 6, 5, 4][turn % 4];
            let mut state = n.entity(entity_id, kind, ALGORITHMS[(turn + index / 12) % 12]);
            r.wait(10);
            federation.entities.extend(r.dis(&Body::EntityState(state.clone()), version));
            r.wait(10);
            state.appearance = n.appearance();
            state.capabilities = n.next() as u32;
            state.location.x += 5.0;
            r.dis(&Body::EntityState(state.clone()), version);
            if index % 5 == 0 {
                let update = EntityStateUpdate {
                    entity_id,
                    velocity: n.vector(100.0),
                    location: state.location,
                    orientation: state.orientation,
                    appearance: n.appearance(),
                    variable_parameters: Vec::new(),
                };
                r.dis(&Body::EntityStateUpdate(update), 7);
            }
            if index % 7 == 3 {
                state.appearance |= DEACTIVATED;
                r.dis(&Body::EntityState(state), version);
            }
        }
        r.input("tick");
    }
}

fn warfare_from_dis(r: &mut Recorder, n: &mut Numbers, count: u16, federation: &mut Federation) {
    for number in 0..count {
        let version = 7 - (number % 3) as u8;
        let fire = n.fire(number);
        r.wait(5);
        federation.interactions.extend(r.dis(&Body::Fire(fire), version));
        federation.interactions.extend(r.dis(&Body::Detonation(n.detonation(&fire)), version));
    }
}

fn radios_from_dis(r: &mut Recorder, n: &mut Numbers, count: u16, federation: &mut Federation) {
    for number in 0..count {
        let version = 7 - (number % 2) as u8;
        let mut transmitter = n.transmitter(number);
        r.wait(5);
        federation.radios.extend(r.dis(&Body::Transmitter(transmitter.clone()), version));
        for scheme in 0..4 {
            let signal = n.signal(&transmitter, number, scheme);
            federation.interactions.extend(r.dis(&Body::Signal(signal), version));
        }
        transmitter.transmit_state = 2;
        transmitter.frequency += 25_000;
        r.dis(&Body::Transmitter(transmitter.clone()), version);
        federation.radios.extend(r.dis(&Body::Receiver(n.receiver(&transmitter, number)), version));
    }
}

/// The values of an object, with the DIS identifier of the entity replaced.
fn identified(values: &str, identifier: &str) -> Vec<String> {
    values
        .split(' ')
        .map(|value| match value.split_once('=') {
            Some(("EntityIdentifier", _)) => format!("EntityIdentifier={identifier}"),
            _ => value.to_owned(),
        })
        .collect()
}

/// Whether an entity turns: its extrapolation is not calculated to the same bit everywhere.
fn turns((_, values): &Made) -> bool {
    let algorithm = values
        .split(' ')
        .find_map(|value| value.strip_prefix("Spatial="))
        .map(|value| octets(&value[..2])[0]);
    algorithm.is_some_and(|algorithm| TURNING.contains(&algorithm))
}

/// Tags of the federation: none, a time in ASCII digits, another.
const TAGS: [&str; 3] = ["", "3030313233414243", "3041424344454630"];

/// What the gateway put in the federation comes back from it, as the objects of another federate: in two
/// parts, for the values missing at first, then with octets changed.
fn objects_to_dis(r: &mut Recorder, n: &mut Numbers, objects: &[&Made]) {
    for (index, (class, values)) in objects.iter().enumerate() {
        let handle = format!("{:08x}", 0x0200_0000 + index);
        r.wait(20);
        r.input(&format!("discovered {handle} {class} hla-{index}"));
        let values = identified(values, &format!("{:04x}003c{:04x}", 500 + index / 100, 1 + index));
        let (first, second) = values.split_at(n.below(values.len() as u64 + 1) as usize);
        for part in [first, second].into_iter().filter(|part| !part.is_empty()) {
            let tag = n.one_of(&TAGS);
            r.input(&format!("reflected {handle} {class} tag={tag} {}", part.join(" ")));
        }
        for _ in 0..2 {
            let (name, value) =
                values[n.below(values.len() as u64) as usize].split_once('=').expect("Name=value");
            // Not the identifiers, nor the dead reckoning algorithm, the first octet of a position.
            let from = usize::from(name == "Spatial");
            let mut octets = octets(value);
            if name.ends_with("Identifier") || octets.len() <= from {
                continue;
            }
            let at = from + n.below((octets.len() - from) as u64) as usize;
            octets[at] ^= 1 << n.below(3);
            if n.below(6) == 0 {
                octets.truncate(octets.len() / 2);
            }
            r.input(&format!("reflected {handle} {class} tag= {name}={}", hex(&octets)));
        }
        if index % 4 == 3 {
            r.wait(1700);
            r.input("tick");
        }
    }
    r.wait(6000);
    r.input("tick");
}

fn some_objects_leave(r: &mut Recorder, n: &mut Numbers, count: usize) {
    for index in 0..count {
        if n.below(2) == 0 {
            r.input(&format!("removed {:08x}", 0x0200_0000 + index));
        }
    }
    r.input("counters");
}

/// The interactions the gateway sent come back from the federation; once more without the tag of a gateway;
/// some with a value cut and another missing.
fn interactions_to_dis(r: &mut Recorder, n: &mut Numbers, interactions: &[Made]) {
    for (class, values) in interactions {
        r.wait(3);
        r.input(&format!("received {class} {values}"));
        let (_, plain) = values.split_once(' ').expect("a tag and values");
        r.input(&format!("received {class} tag= {plain}"));
        if n.below(4) == 0 {
            let mut values: Vec<String> = plain.split(' ').map(str::to_owned).collect();
            let at = n.below(values.len() as u64) as usize;
            let (name, value) = values[at].split_once('=').expect("Name=value");
            values[at] = format!("{name}={}", &value[..value.len() / 4 * 2]);
            if values.len() > 1 {
                values.remove((at + 1) % values.len());
            }
            r.input(&format!("received {class} tag= {}", values.join(" ")));
        }
    }
}

/// The gateway hears itself, a federation object comes back from DIS under another form, an identifier is used
/// on both sides, and another gateway brought an object and interactions.
fn echoes(r: &mut Recorder, n: &mut Numbers, federation: &Federation) {
    let vehicle = federation.entities.iter().find(|made| made.0 == "GroundVehicle" && !turns(made));
    let (class, values) = vehicle.expect("a vehicle that does not turn");
    let with_identifier = |identifier: &str| identified(values, identifier).join(" ");
    r.input(&format!("discovered 02000000 {class} tank"));
    let made = r.input(&format!("reflected 02000000 {class} tag= {}", with_identifier("01f4003c0001")));
    let sent = made.iter().find_map(|line| line.strip_prefix("out dis ")).expect("the tank goes to DIS");
    r.wait(50);
    r.input(&format!("dis {sent}"));
    let mut other_time = octets(sent);
    other_time[6] ^= 1;
    r.input(&format!("dis {}", hex(&other_time)));
    r.wait(6000);
    r.input(&format!("dis {sent}"));
    r.input("tick");

    let mut state = n.entity(EntityId::new(10, 1, 1), TANK, 2);
    r.dis(&Body::EntityState(state.clone()), 7);
    r.input(&format!("discovered 02000001 {class} twin"));
    r.input(&format!("reflected 02000001 {class} tag= {}", with_identifier("000a00010001")));
    r.wait(100);
    state.location.x += 7.0;
    r.dis(&Body::EntityState(state.clone()), 7);
    state.appearance |= DEACTIVATED;
    r.dis(&Body::EntityState(state), 7);

    let mark = hex(b"0A0B0C0D/DIS");
    r.input(&format!("discovered 02000002 {class} dis.9.9.9"));
    r.input(&format!("reflected 02000002 {class} tag={mark} {}", with_identifier("000900090009")));
    for (class, values) in federation.interactions.iter().step_by(7) {
        r.input(&format!("received {class} {values}"));
    }
    r.wait(2000);
    r.input("tick");
    for input in ["removed 02000002", "removed 02000001", "lost", "counters"] {
        r.input(input);
    }
}

fn main_scenario() -> Vec<String> {
    let mut r = Recorder::new();
    for (seed, version, timestamps, rounds) in [(1, 7, "relative", 3), (2, 6, "absolute", 2)] {
        let (n, output) = (&mut Numbers(seed), ToDis { version, timestamps });
        let mut federation = Federation::default();
        r.part(&format!("Entities from DIS; to DIS, version {version} and {timestamps} timestamps"));
        r.core(output, "alone");
        entities_from_dis(&mut r, n, rounds, &mut federation);
        r.part("Fires and detonations from DIS");
        warfare_from_dis(&mut r, n, 8, &mut federation);
        r.part("Radios from DIS");
        radios_from_dis(&mut r, n, 16, &mut federation);
        r.part("Values asked for");
        for (handle, class) in r.registered.clone().into_iter().step_by(9) {
            let names = match class.as_str() {
                "RadioTransmitter" => "Frequency WorldLocation RadioIndex",
                "RadioReceiver" => "RadioIndex",
                _ => "EntityType Spatial Marking",
            };
            r.input(&format!("provide {handle} {class} {names}"));
        }
        r.part("The federation is lost and comes back, DIS falls silent");
        r.input("lost");
        r.wait(1000);
        r.input("connected");
        for _ in 0..8 {
            r.wait(2500);
            r.input("tick");
        }
        r.input("counters");

        r.part("Entities and radios to DIS");
        r.core(output, "alone");
        let still = federation.entities.iter().filter(|made| !turns(made));
        let objects: Vec<&Made> = still.chain(&federation.radios).collect();
        objects_to_dis(&mut r, n, &objects);
        some_objects_leave(&mut r, n, objects.len());
        r.part("Interactions to DIS, through a gateway that relays");
        r.core(output, "relay");
        let radios: Vec<&Made> = federation.radios.iter().collect();
        objects_to_dis(&mut r, n, &radios);
        interactions_to_dis(&mut r, n, &federation.interactions);
        r.input("shutdown");
        r.input("counters");
        r.part("Echoes, an identifier used twice, another gateway");
        r.core(output, "alone");
        echoes(&mut r, n, &federation);
    }
    r.lines
}

/// Every type of PDU, both ways.
fn sample() -> Vec<String> {
    let (mut r, n) = (Recorder::new(), &mut Numbers(3));
    let output = ToDis { version: 7, timestamps: "relative" };
    let mut federation = Federation::default();
    r.part("From DIS");
    r.core(output, "alone");
    let mut state = n.entity(EntityId::new(10, 1, 1), TANK, 2);
    federation.entities.extend(r.dis(&Body::EntityState(state.clone()), 7));
    state.location.x += 5.0;
    let update = EntityStateUpdate {
        entity_id: state.entity_id,
        velocity: state.velocity,
        location: state.location,
        orientation: state.orientation,
        appearance: n.appearance(),
        variable_parameters: Vec::new(),
    };
    r.dis(&Body::EntityStateUpdate(update), 7);
    warfare_from_dis(&mut r, n, 1, &mut federation);
    radios_from_dis(&mut r, n, 1, &mut federation);
    state.appearance |= DEACTIVATED;
    r.dis(&Body::EntityState(state), 7);
    r.part("To DIS");
    r.core(output, "relay");
    let objects: Vec<&Made> = federation.entities.iter().chain(&federation.radios).collect();
    objects_to_dis(&mut r, n, &objects);
    interactions_to_dis(&mut r, n, &federation.interactions);
    r.input("shutdown");
    r.lines
}

/// An entity for each algorithm that turns, and its heartbeats.
fn turning() -> Vec<String> {
    let (mut r, n) = (Recorder::new(), &mut Numbers(4));
    let output = ToDis { version: 7, timestamps: "relative" };
    r.part("Entities that turn, from DIS");
    r.core(output, "alone");
    let mut made = Vec::new();
    for (index, algorithm) in TURNING.into_iter().enumerate() {
        let mut state = n.entity(EntityId::new(10, 1, 1 + index as u16), TANK, algorithm);
        state.variable_parameters.clear();
        state.appearance &= !FROZEN;
        made.extend(r.dis(&Body::EntityState(state), 7));
    }
    r.part("The same to DIS, with their heartbeats");
    r.core(output, "alone");
    for (index, (class, values)) in made.iter().enumerate() {
        r.wait(300);
        r.input(&format!("discovered 0200000{index} {class} hla-{index}"));
        let values = identified(values, &format!("01f4003c000{index}")).join(" ");
        r.input(&format!("reflected 0200000{index} {class} tag= {values}"));
    }
    for _ in 0..4 {
        r.wait(5300);
        r.input("tick");
    }
    r.lines
}

/// The first 64 bits of the SHA-256 of the lines, each with its end of line.
fn digest(lines: &[&String]) -> String {
    let mut digest = Sha256::new();
    for line in lines {
        digest.update(line);
        digest.update("\n");
    }
    hex(&digest.finalize()[..8])
}

/// A line of the digests, and the lines of the recording it stands for.
struct Reduced<'a> {
    text: String,
    stands_for: Vec<&'a String>,
}

/// A recording reduced: for each part its title, a digest for each output and one for all its inputs.
fn reduced(recording: &[String]) -> Vec<Reduced<'_>> {
    let mut lines = Vec::new();
    for part in recording.chunk_by(|_, next| !next.starts_with('#')) {
        lines.push(Reduced { text: part[0].clone(), stands_for: Vec::new() });
        let (inputs, outputs): (Vec<&String>, Vec<&String>) =
            part[1..].iter().partition(|line| line.starts_with("in "));
        for output in outputs {
            let kind = output.split(' ').nth(1).unwrap_or_default();
            lines.push(Reduced { text: format!("{kind} {}", digest(&[output])), stands_for: vec![output] });
        }
        lines.push(Reduced {
            text: format!("inputs {} {}", inputs.len(), digest(&inputs)),
            stands_for: inputs,
        });
    }
    lines
}

/// The input that made an output of a recording.
fn input_of<'a>(recording: &'a [String], output: &String) -> &'a str {
    let at = recording.iter().position(|line| std::ptr::eq(line, output)).expect("a line of the recording");
    recording[..at].iter().rfind(|line| line.starts_with("in ")).map_or("", String::as_str)
}

/// Compares a recording with its digests; the number of outputs.
fn compare_with_digests(recording: &[String], expected: &str) -> usize {
    let made = reduced(recording);
    let (mut part, mut number, mut outputs) = ("", 0, 0);
    for (made, expected) in made.iter().zip(expected.lines()) {
        if made.text.starts_with('#') {
            (part, number) = (&made.text, 0);
        } else if made.stands_for.len() == 1 && made.stands_for[0].starts_with("out ") {
            number += 1;
            outputs += 1;
        }
        if made.text != expected {
            let what = match made.stands_for[..] {
                [output] if output.starts_with("out ") => {
                    format!("output {number}\n  {output}\nof the input\n  {}", input_of(recording, output))
                }
                _ => "the inputs, made with the outputs before them".to_owned(),
            };
            panic!(
                "not what version 0.2.0 did, in the part \"{part}\":\n{what}\n\
                 digest {}, expected {expected}; for the whole text, see `write_the_recordings`",
                made.text
            );
        }
    }
    assert_eq!(made.len(), expected.lines().count(), "outputs more, or less, than version 0.2.0");
    outputs
}

/// Compares two recordings line by line; the number of outputs.
fn compare(recording: &[String], expected: &str, same: impl Fn(&str, &str) -> bool) -> usize {
    for (number, (made, expected)) in recording.iter().zip(expected.lines()).enumerate() {
        assert!(
            same(made, expected),
            "not what version 0.2.0 did, line {}:\n  {made}\nexpected\n  {expected}\nafter\n  {}",
            number + 1,
            recording[..number].iter().rfind(|line| line.starts_with("in ")).map_or("", String::as_str)
        );
    }
    assert_eq!(recording.len(), expected.lines().count(), "lines more, or less, than version 0.2.0");
    recording.iter().filter(|line| line.starts_with("out ")).count()
}

/// The types of the PDUs of the lines that begin so.
fn pdu_types(recording: &[String], beginning: &str) -> BTreeSet<u8> {
    recording
        .iter()
        .filter_map(|line| line.strip_prefix(beginning))
        .map(|pdu| octets(&pdu[4..6])[0])
        .collect()
}

/// Whether two lines are the same, but for the last bit of the numbers an entity that turns is extrapolated to:
/// the velocity, the location and the orientation of an Entity State PDU.
///
/// They are calculated in 64 bits with the sines, cosines and arc tangents of the system, which are right to
/// about one unit in the last place and not to the same one everywhere. What comes out is rounded once: to 32
/// bits (velocity, orientation), or by the addition of a displacement of a few kilometres to a location of some
/// thousands (its last bit is worth a nanometre). An error so far below the last bit of the result can move it
/// by one, when the exact value is next to the middle of two numbers, and never by more.
fn nearly(made: &str, expected: &str) -> bool {
    if made == expected {
        return true;
    }
    let (Some(made), Some(expected)) = (made.strip_prefix("out dis "), expected.strip_prefix("out dis "))
    else {
        return false;
    };
    let (made, expected) = (octets(made), octets(expected));
    let entity_state = made.len() == expected.len() && made.len() >= 144 && made[2] == 1 && expected[2] == 1;
    entity_state
        && made[..36] == expected[..36]
        && made[84..] == expected[84..]
        && neighbours::<4>(&made[36..48], &expected[36..48])
        && neighbours::<8>(&made[48..72], &expected[48..72])
        && neighbours::<4>(&made[72..84], &expected[72..84])
}

/// Whether the floating-point numbers of `N` octets are equal, or next to each other: of one sign, their bits
/// are integers in the order of the numbers.
fn neighbours<const N: usize>(made: &[u8], expected: &[u8]) -> bool {
    let bits = |octets: &[u8; N]| octets.iter().fold(0_u64, |bits, octet| (bits << 8) | u64::from(*octet));
    let pairs = made.as_chunks::<N>().0.iter().zip(expected.as_chunks::<N>().0);
    pairs.map(|(made, expected)| bits(made).abs_diff(bits(expected))).all(|distance| distance <= 1)
}

#[test]
fn the_core_does_on_the_rpr_fom_2_what_version_0_2_0_did() {
    let outputs = compare_with_digests(&main_scenario(), include_str!("data/rpr-fom-2.0-digests.txt"));
    assert_eq!(outputs, 2442);
}

#[test]
fn every_type_of_pdu_does_in_full_what_it_did_in_version_0_2_0() {
    let recording = sample();
    assert_eq!(compare(&recording, include_str!("data/rpr-fom-2.0-sample.txt"), str::eq), 43);
    // Entity State, Fire, Detonation, Transmitter, Signal, Receiver, and Entity State Update, which the gateway
    // does not send.
    assert_eq!(pdu_types(&recording, "in dis "), BTreeSet::from([1, 2, 3, 25, 26, 27, 67]));
    assert_eq!(pdu_types(&recording, "out dis "), BTreeSet::from([1, 2, 3, 25, 26, 27]));
}

/// The recording was made on macOS ARM, where it is the same to the bit.
#[test]
fn entities_that_turn_do_what_they_did_in_version_0_2_0() {
    let same = if cfg!(all(target_os = "macos", target_arch = "aarch64")) { str::eq } else { nearly };
    let outputs = compare(&turning(), include_str!("data/rpr-fom-2.0-turning.txt"), same);
    assert_eq!(outputs, 35);
}

#[test]
fn nearly_the_same_is_one_unit_in_the_last_place_of_three_fields() {
    let recording = include_str!("data/rpr-fom-2.0-turning.txt");
    let line = recording.lines().find(|line| line.starts_with("out dis ")).expect("a PDU");
    let pdu = octets(line.strip_prefix("out dis ").expect("a PDU"));
    let changed = |at: usize, by: u8| {
        let mut pdu = pdu.clone();
        pdu[at] ^= by;
        format!("out dis {}", hex(&pdu))
    };
    assert!(nearly(line, line));
    // The last octet of each number: 32 bits from 36, 64 bits from 48, 32 bits from 72.
    let last = [39, 43, 47, 55, 63, 71, 75, 79, 83];
    for at in 0..pdu.len() {
        assert_eq!(nearly(&changed(at, 1), line), last.contains(&at), "octet {at}");
        assert!(!nearly(&changed(at, 4), line), "octet {at}");
    }
    assert!(!nearly(&line[..line.len() - 2], line));
}

/// Writes the recordings in full, and the digests, to the directory `REFERENCE_DIRECTORY`: to be read, or to
/// compare what two versions do.
#[test]
#[ignore = "writes files"]
fn write_the_recordings() {
    let directory = std::env::var_os("REFERENCE_DIRECTORY").expect("REFERENCE_DIRECTORY, where to write");
    let write = |name: &str, lines: &[String]| {
        std::fs::write(std::path::Path::new(&directory).join(name), lines.join("\n") + "\n").expect(name);
    };
    let main = main_scenario();
    let digests: Vec<String> = reduced(&main).into_iter().map(|line| line.text).collect();
    write("rpr-fom-2.0.txt", &main);
    write("rpr-fom-2.0-digests.txt", &digests);
    write("rpr-fom-2.0-sample.txt", &sample());
    write("rpr-fom-2.0-turning.txt", &turning());
}
