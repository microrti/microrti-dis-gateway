//! The core of the gateway: a deterministic state machine without input or output of its own.
//!
//! It is fed DIS datagrams ([`Bridge::on_datagram`]), events of the federation ([`Bridge::on_hla`]) and
//! the passing of time ([`Bridge::on_tick`]); it answers with [`Output`]s: PDUs to send on DIS, commands
//! for the federation. The network and the RTI are elsewhere (`crate::net`, `crate::hla`), so every rule
//! below is tested without either.
//!
//! # Who owns what
//!
//! Every object belongs to one side. An object heard first on DIS is a *DIS object*: the gateway
//! registers it in the federation and keeps it updated. An object discovered in the federation is a
//! *federation object*: the gateway sends it to DIS. The anti-echo rules follow from that, in three
//! layers:
//!
//! 1. every PDU sent is fingerprinted ([`echo::EchoFilter`]); the same octets coming back are dropped;
//! 2. a DIS PDU about a federation object (its entity, its transmitter, an event it fired) is dropped,
//!    whatever its octets: a late echo, or another simulator using the same identifier;
//! 3. a federation object whose DIS identifier is used by a DIS object is not sent to DIS (a conflict,
//!    logged), and interactions about DIS objects are not sent back to DIS. The gateway never receives
//!    reflections of its own objects nor its own interactions (the RTI does not deliver them, and the
//!    federate adapter drops any callback produced by this federate).
//!
//! # Life cycle
//!
//! A DIS object silent for longer than its timeout is deleted from the federation, and so is an entity
//! whose appearance says it is deactivated. A federation object is sent to DIS at each reflection and at
//! least once per heartbeat, its position extrapolated by its dead reckoning algorithm; when it is
//! removed, a last Entity State says it is deactivated. When the link to the federation is lost, every
//! federation object is deactivated on DIS; when it comes back, every DIS object is registered again.
//!
//! A federation execution uses the RPR FOM 2.0 or 3.0 ([`RprVersion`]), whose octets differ: the values the
//! federation has are made again from the last PDUs when the next one does not use the same.

pub mod echo;
pub mod stats;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::time::{Duration, Instant, SystemTime};

use microrti_client::{Bytes, ObjectInstanceHandle};
use tracing::{debug, info, warn};

use crate::config::{Config, TranslateConfig, seconds};
use crate::dis::frame::{Frame, FrameIssue, PduHeader, SplitOptions, split};
use crate::dis::legacy::Legacy;
use crate::dis::mapping;
use crate::dis::mapping::v3::{Loss, loss};
use crate::dis::names::pdu_type_name;
use crate::dis::pdu::{
    self, Body, Detonation, EntityState, EntityStateUpdate, Fire, Receiver, Signal, Transmitter,
};
use crate::dis::timestamp::{SimulatorClocks, timestamp_at, timestamp_of};
use crate::dis::wire::{EntityId, MunitionDescriptor, SimulationAddress};
use crate::geo::{
    DeadReckoning, EulerAngles, KinematicState, Vector3, extrapolate, extrapolate_in_body_axes,
};
use crate::rpr::datatypes::{EntityIdentifier, Spatial, Vector32, WorldLocation};
use crate::rpr::encoding::{RtiObjectId, from_bytes};
use crate::rpr::radio::{RadioSignal, ReceiverAttributes, TransmitterAttributes};
use crate::rpr::v3::datatypes::{OtherParameters, SpatialVariant};
use crate::rpr::v3::parameters::Layout;
use crate::rpr::v3::tag::UserTag;
use crate::rpr::v3::warfare::Detonated;
use crate::rpr::{
    AttributeName, AttributeValues, EntityAttributes, InteractionClass, MunitionDetonation, ObjectClass,
    ParameterValues, RprVersion, WeaponFire, attr, class_of, v3,
};

pub use echo::EchoFilter;
pub use stats::Stats;

/// The settings of the core.
#[derive(Clone, Debug)]
pub struct BridgeConfig {
    /// The exercise.
    pub exercise: u8,
    /// The DIS version of the PDUs sent.
    pub output_version: u8,
    /// Whether timestamps are marked absolute.
    pub absolute_timestamps: bool,
    /// The cutting of datagrams.
    pub split: SplitOptions,
    /// The tolerance for older simulators.
    pub legacy: Legacy,
    /// What is translated.
    pub translate: TranslateConfig,
    /// RPR FOM 3.0: how `VariableParametersArray` is written.
    pub variable_parameters: Layout,
    /// Silence after which a DIS entity is deleted.
    pub entity_timeout: Duration,
    /// Silence after which a DIS transmitter or receiver is deleted.
    pub radio_timeout: Duration,
    /// Heartbeat of federation entities on DIS.
    pub heartbeat: Duration,
    /// Heartbeat of federation transmitters and receivers on DIS.
    pub radio_heartbeat: Duration,
    /// How long the PDUs sent are remembered.
    pub echo_window: Duration,
}

impl BridgeConfig {
    /// The settings of a configuration.
    pub fn from_config(config: &Config) -> Self {
        BridgeConfig {
            exercise: config.dis.exercise_id,
            output_version: config.dis.output_version,
            absolute_timestamps: config.dis.timestamp == crate::config::TimestampKind::Absolute,
            split: SplitOptions {
                accept_versions: config.legacy.accept_versions.clone(),
                lenient_length: config.legacy.lenient_length,
                realign_bundles: config.legacy.realign_bundles,
            },
            legacy: Legacy::new(config.legacy.clean_marking, &config.legacy.senders),
            translate: config.translate.clone(),
            variable_parameters: config.hla.variable_parameters,
            entity_timeout: seconds(config.timing.entity_timeout),
            radio_timeout: seconds(config.timing.radio_timeout),
            heartbeat: seconds(config.timing.heartbeat),
            radio_heartbeat: seconds(config.timing.radio_heartbeat),
            echo_window: seconds(config.timing.echo_window),
        }
    }
}

impl Default for BridgeConfig {
    fn default() -> Self {
        BridgeConfig::from_config(&Config::default())
    }
}

/// A moment: the monotonic clock for durations, the wall clock for DIS timestamps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moment {
    /// Monotonic time.
    pub now: Instant,
    /// Wall-clock time.
    pub wall: SystemTime,
}

impl Moment {
    /// The current moment.
    pub fn current() -> Self {
        Moment { now: Instant::now(), wall: SystemTime::now() }
    }

    /// The moment `duration` later.
    pub fn after(self, duration: Duration) -> Self {
        Moment { now: self.now + duration, wall: self.wall + duration }
    }
}

/// The gateway's own identifier of an object it registers in the federation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectKey(pub u64);

/// What the core asks of the federation.
#[derive(Clone, Debug, PartialEq)]
pub enum HlaCommand {
    /// Register an object, preferably under `name`, and give it its first values.
    Register {
        /// The gateway's key.
        key: ObjectKey,
        /// The class.
        class: ObjectClass,
        /// The preferred object instance name.
        name: String,
        /// The values.
        values: AttributeValues,
        /// The user-supplied tag.
        tag: Bytes,
    },
    /// Update attributes of a registered object.
    Update {
        /// The gateway's key.
        key: ObjectKey,
        /// The values.
        values: AttributeValues,
        /// The user-supplied tag.
        tag: Bytes,
    },
    /// Delete a registered object.
    Delete {
        /// The gateway's key.
        key: ObjectKey,
    },
    /// Send an interaction.
    Send {
        /// The class.
        class: InteractionClass,
        /// The values.
        values: ParameterValues,
        /// The user-supplied tag.
        tag: Bytes,
    },
    /// Ask the owner of a discovered object for its current values.
    RequestUpdate {
        /// The object.
        object: ObjectInstanceHandle,
        /// Its class.
        class: ObjectClass,
    },
}

/// What the federation tells the core.
#[derive(Clone, Debug, PartialEq)]
pub enum HlaEvent {
    /// An object the gateway asked to register is registered.
    Registered {
        /// The gateway's key.
        key: ObjectKey,
        /// The object.
        object: ObjectInstanceHandle,
        /// Its name, which may differ from the one asked for.
        name: String,
    },
    /// An object could not be registered.
    RegistrationFailed {
        /// The gateway's key.
        key: ObjectKey,
        /// Why.
        reason: String,
    },
    /// An object of another federate is discovered.
    Discovered {
        /// The object.
        object: ObjectInstanceHandle,
        /// Its class as known to the gateway.
        class: ObjectClass,
        /// Its name.
        name: String,
    },
    /// Attribute values of a discovered object.
    Reflected {
        /// The object.
        object: ObjectInstanceHandle,
        /// The values.
        values: AttributeValues,
        /// The user-supplied tag.
        tag: Bytes,
    },
    /// A discovered object is removed.
    Removed {
        /// The object.
        object: ObjectInstanceHandle,
    },
    /// An interaction of another federate.
    Received {
        /// The class.
        class: InteractionClass,
        /// The values.
        values: ParameterValues,
        /// The user-supplied tag.
        tag: Bytes,
    },
    /// Another federate asks for the values of an object of the gateway.
    ProvideUpdate {
        /// The object.
        object: ObjectInstanceHandle,
        /// The attributes asked for.
        attributes: Vec<AttributeName>,
    },
    /// A gateway produced this object, or an interaction (`None`): told by the type of its federate on the RPR
    /// FOM 3.0.
    OtherGateway {
        /// The object, when it is one.
        object: Option<ObjectInstanceHandle>,
    },
}

/// What the core produces.
#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    /// A PDU to send on DIS.
    Dis(Vec<u8>),
    /// A command for the federation.
    Hla(HlaCommand),
}

/// The DIS identity of an object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DisKey {
    /// An entity.
    Entity(EntityId),
    /// A transmitter: its entity and radio number.
    Transmitter(EntityId, u16),
    /// A receiver: its entity and radio number.
    Receiver(EntityId, u16),
}

impl DisKey {
    /// The object instance name the gateway asks for: `dis.<site>.<application>.<entity>`, with `.tx<n>`
    /// or `.rx<n>` for radios.
    pub fn object_name(&self) -> String {
        let entity =
            |id: &EntityId| format!("dis.{}.{}.{}", id.address.site, id.address.application, id.number);
        match self {
            DisKey::Entity(id) => entity(id),
            DisKey::Transmitter(id, radio) => format!("{}.tx{radio}", entity(id)),
            DisKey::Receiver(id, radio) => format!("{}.rx{radio}", entity(id)),
        }
    }

    /// The key of a name made by [`DisKey::object_name`].
    pub fn from_object_name(name: &str) -> Option<DisKey> {
        let rest = name.strip_prefix("dis.")?;
        let mut parts = rest.split('.');
        let mut number = || parts.next().and_then(|part| part.parse::<u16>().ok());
        let id = EntityId::new(number()?, number()?, number()?);
        match parts.next() {
            None => Some(DisKey::Entity(id)),
            Some(radio) => {
                let (transmitter, number) = if let Some(n) = radio.strip_prefix("tx") {
                    (true, n)
                } else {
                    (false, radio.strip_prefix("rx")?)
                };
                let number = number.parse().ok()?;
                if parts.next().is_some() {
                    return None;
                }
                Some(if transmitter { DisKey::Transmitter(id, number) } else { DisKey::Receiver(id, number) })
            }
        }
    }

    fn entity(&self) -> EntityId {
        match self {
            DisKey::Entity(id) | DisKey::Transmitter(id, _) | DisKey::Receiver(id, _) => *id,
        }
    }

    fn is_radio(&self) -> bool {
        !matches!(self, DisKey::Entity(_))
    }
}

/// What follows the timestamp in the tag of everything a gateway brings from DIS into the federation.
pub const GATEWAY_MARK: &str = "/DIS";

/// The user-supplied tag of an update or interaction from DIS: the DIS timestamp as eight hexadecimal
/// ASCII digits, as the RPR FOM asks, then [`GATEWAY_MARK`], by which other gateways know that it came
/// from DIS.
pub fn timestamp_tag(timestamp: u32) -> Bytes {
    Bytes::from(format!("{timestamp:08X}{GATEWAY_MARK}"))
}

/// Whether a tag says that a gateway brought the value from DIS.
pub fn is_gateway_tag(tag: &[u8]) -> bool {
    tag.get(8..).is_some_and(|rest| rest.starts_with(GATEWAY_MARK.as_bytes()))
}

/// The DIS timestamp of a tag made by [`timestamp_tag`] (the first eight octets).
pub fn tag_timestamp(tag: &[u8]) -> Option<u32> {
    let digits = std::str::from_utf8(tag.get(..8)?).ok()?;
    u32::from_str_radix(digits, 16).ok()
}

/// What the last PDUs said of a DIS object.
#[derive(Clone, Debug)]
enum DisState {
    /// An Entity State, with what the Entity State Updates after it changed, and its PDU status.
    Entity(Box<EntityState>, u8),
    /// A radio PDU and its PDU status; that of a transmitter with its DIS version too, which says how some of its
    /// records are laid out.
    Transmitter(Box<Transmitter>, u8, u8),
    Receiver(Receiver, u8),
}

/// When a PDU was sent, and when it came.
#[derive(Clone, Copy, Debug)]
struct Heard {
    /// The DIS timestamp.
    timestamp: u32,
    /// The date it stands for, microseconds since 1970-01-01T00:00:00Z.
    date: i64,
    at: Moment,
}

/// A DIS object registered (or being registered) in the federation.
#[derive(Debug)]
struct DisObject {
    key: ObjectKey,
    /// Its object class; none if the RPR FOM of the federation has no class for it, which then does not see it.
    class: Option<ObjectClass>,
    name: String,
    state: DisState,
    last_heard: Heard,
    /// The values the federation has.
    sent: AttributeValues,
    /// Whether it is registered in the current session with the federation.
    registered: bool,
    /// Whether the last registration was refused (logged once).
    refused: bool,
    object: Option<ObjectInstanceHandle>,
}

/// The kind of a federation object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Entity,
    Transmitter,
    Receiver,
}

/// An object of the federation.
#[derive(Debug)]
struct HlaObject {
    kind: Kind,
    class: ObjectClass,
    name: String,
    values: AttributeValues,
    /// Its DIS identity, once its values give one.
    dis: Option<DisKey>,
    conflict: bool,
    /// A transmitter's stream tag.
    stream_tag: Option<u64>,
    /// Whether another gateway brought it from DIS (its updates carry [`GATEWAY_MARK`]).
    from_gateway: bool,
    /// When its `Spatial` last came: where dead reckoning starts.
    spatial_at: Option<Instant>,
    /// When it was last sent to DIS.
    sent_at: Option<Instant>,
}

/// The core of the gateway.
#[derive(Debug)]
pub struct Bridge {
    config: BridgeConfig,
    /// The RPR FOM of the federation execution, the last one while the link is down.
    version: RprVersion,
    /// What dates the PDUs.
    clocks: SimulatorClocks,
    echo: EchoFilter,
    dis_objects: BTreeMap<DisKey, DisObject>,
    dis_by_key: BTreeMap<ObjectKey, DisKey>,
    dis_by_name: BTreeMap<String, DisKey>,
    dis_by_object: BTreeMap<ObjectInstanceHandle, DisKey>,
    hla_objects: BTreeMap<ObjectInstanceHandle, HlaObject>,
    hla_by_dis: BTreeMap<DisKey, ObjectInstanceHandle>,
    hla_by_name: BTreeMap<String, ObjectInstanceHandle>,
    /// Federation transmitters by stream tag: how encoded audio names its transmitter. In the RPR FOM 2.0, the last
    /// one to take the tag.
    hla_by_stream: BTreeMap<u64, ObjectInstanceHandle>,
    /// Every federation transmitter of each stream tag: in the RPR FOM 3.0 several may carry one audio stream.
    hla_sharing_stream: BTreeSet<(u64, ObjectInstanceHandle)>,
    next_key: u64,
    hla_up: bool,
    outputs: Vec<Output>,
    stats: Stats,
}

/// What a federation object or interaction becomes on DIS.
struct ForDis {
    body: Body,
    /// The PDU status.
    status: u8,
    /// What DIS has no place for.
    losses: Vec<Loss>,
    /// The names that give no DIS identifier.
    unknown_names: Vec<String>,
}

impl ForDis {
    /// A PDU without a status, from which nothing is missing.
    fn whole(body: Body) -> Self {
        ForDis { body, status: 0, losses: Vec::new(), unknown_names: Vec::new() }
    }
}

/// How many PDUs the echo filter remembers at most.
const ECHO_CAPACITY: usize = 1 << 16;

impl Bridge {
    /// A core with no object, the federation not connected yet.
    pub fn new(config: BridgeConfig) -> Self {
        Bridge {
            echo: EchoFilter::new(config.echo_window, ECHO_CAPACITY),
            config,
            version: RprVersion::V2,
            clocks: SimulatorClocks::default(),
            dis_objects: BTreeMap::new(),
            dis_by_key: BTreeMap::new(),
            dis_by_name: BTreeMap::new(),
            dis_by_object: BTreeMap::new(),
            hla_objects: BTreeMap::new(),
            hla_by_dis: BTreeMap::new(),
            hla_by_name: BTreeMap::new(),
            hla_by_stream: BTreeMap::new(),
            hla_sharing_stream: BTreeSet::new(),
            next_key: 1,
            hla_up: false,
            outputs: Vec::new(),
            stats: Stats::default(),
        }
    }

    /// The outputs produced since the last call.
    pub fn drain(&mut self) -> Vec<Output> {
        std::mem::take(&mut self.outputs)
    }

    /// The counters.
    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    /// How many DIS objects are in the federation, and how many federation objects are on DIS.
    pub fn object_counts(&self) -> (usize, usize) {
        let in_federation = self.dis_objects.values().filter(|object| object.class.is_some()).count();
        (in_federation, self.hla_objects.len())
    }

    /// Whether the link to the federation is up.
    pub fn is_hla_up(&self) -> bool {
        self.hla_up
    }

    // ---- the federation link ----

    /// The link to a federation that uses this version of the RPR FOM is up: every DIS object is registered
    /// (again).
    pub fn hla_connected(&mut self, version: RprVersion, at: Moment) {
        self.hla_up = true;
        let keys: Vec<DisKey> = self.dis_objects.keys().copied().collect();
        if version != self.version {
            self.version = version;
            // Entities first, then transmitters, then receivers (the order of the keys): each names the ones before.
            for key in &keys {
                self.translate_again(key);
            }
        }
        let now = timestamp_tag(self.now_timestamp(at));
        for key in keys {
            let tag = match (version, self.dis_objects.get(&key)) {
                (RprVersion::V3, Some(object)) => self.tag(&object.last_heard),
                _ => now.clone(),
            };
            self.register(key, tag);
        }
    }

    /// Makes the class and the values of a DIS object again, for another version of the RPR FOM.
    fn translate_again(&mut self, key: &DisKey) {
        let Some(object) = self.dis_objects.get(key) else { return };
        let made = self.translated(&object.state);
        if made.is_none() {
            let state = object.state.clone();
            self.count_without_class(&state);
        }
        let Some(object) = self.dis_objects.get_mut(key) else { return };
        (object.class, object.sent) = made.map_or_else(Default::default, |(class, sent)| (Some(class), sent));
    }

    /// The link to the federation is lost: every federation object leaves DIS, every DIS object will be
    /// registered again.
    pub fn hla_lost(&mut self, at: Moment) {
        self.hla_up = false;
        self.deactivate_federation_objects(at);
        self.dis_by_name.clear();
        for (key, object) in &mut self.dis_objects {
            object.registered = false;
            object.object = None;
            // A name the RTI chose in the lost session is of no use in the next one.
            object.name = key.object_name();
            self.dis_by_name.insert(object.name.clone(), *key);
        }
        self.dis_by_object.clear();
    }

    /// The gateway stops: every federation object leaves DIS. The DIS objects leave the federation when
    /// the gateway resigns.
    pub fn shutdown(&mut self, at: Moment) {
        self.deactivate_federation_objects(at);
    }

    fn deactivate_federation_objects(&mut self, at: Moment) {
        let objects: Vec<ObjectInstanceHandle> = self.hla_objects.keys().cloned().collect();
        for object in objects {
            self.leave_dis(&object, at);
        }
        self.hla_objects.clear();
        self.hla_by_dis.clear();
        self.hla_by_name.clear();
        self.hla_by_stream.clear();
        self.hla_sharing_stream.clear();
    }

    // ---- DIS in ----

    /// A datagram from the DIS network.
    pub fn on_datagram(&mut self, datagram: &[u8], source: SocketAddr, at: Moment) {
        self.stats.datagrams_in += 1;
        let cut = split(datagram, &self.config.split);
        for issue in &cut.issues {
            self.stats.frame_issues += 1;
            match issue {
                FrameIssue::Garbage { offset, len, reason } => {
                    debug!(%source, offset, len, "dropped octets of a datagram: {reason}");
                }
                FrameIssue::BadLength { offset, length, available } => {
                    debug!(%source, offset, length, available, "dropped the end of a datagram: bad length field");
                }
            }
        }
        for frame in &cut.frames {
            self.on_frame(frame, source, at);
        }
    }

    fn on_frame(&mut self, frame: &Frame<'_>, source: SocketAddr, at: Moment) {
        let header = frame.header;
        *self.stats.pdus_in.entry(header.pdu_type).or_insert(0) += 1;
        if header.exercise != self.config.exercise {
            self.stats.other_exercise += 1;
            return;
        }
        if self.echo.is_echo(frame.octets, at.now) {
            self.stats.echoes += 1;
            return;
        }
        if frame.length_repaired {
            self.stats.length_repaired += 1;
        }
        if !pdu::is_translated(header.pdu_type) {
            self.not_translated(frame, source);
            return;
        }
        let decoded = match pdu::decode(frame) {
            Ok(Some(decoded)) => decoded,
            Ok(None) => return,
            Err(error) => {
                self.stats.malformed += 1;
                debug!(%source, pdu = pdu_type_name(header.pdu_type), version = header.version, "malformed PDU: {error}");
                return;
            }
        };
        if !self.config.translate.dis_to_hla {
            self.stats.switched_off += 1;
            return;
        }
        let entities = self.config.translate.entities;
        let warfare = self.config.translate.warfare;
        let radio = self.config.translate.radio;
        let heard = self.heard(sender(&decoded.body), header.timestamp, at);
        match decoded.body {
            Body::EntityState(pdu) if entities => self.entity_state(pdu, header.status, heard),
            Body::EntityStateUpdate(pdu) if entities => self.entity_state_update(&pdu, heard),
            Body::Fire(pdu) if warfare => self.fire(&pdu, header.status, self.tag(&heard)),
            Body::Detonation(pdu) if warfare => self.detonation(&pdu, header.status, self.tag(&heard)),
            Body::Transmitter(pdu) if radio => self.transmitter(pdu, header.status, header.version, heard),
            Body::Signal(pdu) if radio => self.signal(&pdu, header.status, self.tag(&heard)),
            Body::Receiver(pdu) if radio => self.receiver(pdu, header.status, heard),
            _ => self.stats.switched_off += 1,
        }
    }

    /// Dates a PDU by the clock of the simulator that sent it.
    fn heard(&mut self, sender: SimulationAddress, timestamp: u32, at: Moment) -> Heard {
        let before = self.clocks.hours_chosen_again();
        let date = self.clocks.moment(sender.site, sender.application, timestamp, at.wall);
        if self.version == RprVersion::V3 {
            self.stats.hours_chosen_again += self.clocks.hours_chosen_again() - before;
        }
        Heard { timestamp, date, at }
    }

    /// The user-supplied tag of what a PDU said.
    fn tag(&self, heard: &Heard) -> Bytes {
        match self.version {
            RprVersion::V2 => timestamp_tag(heard.timestamp),
            RprVersion::V3 => {
                UserTag { timestamp: heard.date, is_absolute: heard.timestamp & 1 == 1 }.to_bytes()
            }
        }
    }

    /// The DIS timestamp of values that came with this tag.
    fn timestamp_of_tag(&self, tag: &[u8], at: Moment) -> u32 {
        let given = match self.version {
            RprVersion::V2 => tag_timestamp(tag),
            RprVersion::V3 => UserTag::read(tag).map(|tag| timestamp_of(tag.timestamp, tag.is_absolute)),
        };
        given.unwrap_or_else(|| self.now_timestamp(at))
    }

    fn not_translated(&mut self, frame: &Frame<'_>, source: SocketAddr) {
        let header = frame.header;
        let count = self.stats.not_translated.entry(header.pdu_type).or_insert(0);
        *count += 1;
        if *count == 1 {
            let preview: String = frame
                .octets
                .iter()
                .take(48)
                .map(|octet| format!("{octet:02x}"))
                .collect::<Vec<_>>()
                .join(" ");
            let name = pdu_type_name(header.pdu_type);
            if name == "unknown" {
                warn!(%source, pdu_type = header.pdu_type, version = header.version, family = header.family,
                    length = frame.octets.len(), "first PDU of an unknown type, passed over (not translated): {preview}");
            } else {
                info!(%source, pdu = name, pdu_type = header.pdu_type, version = header.version,
                    length = frame.octets.len(), "first PDU of a type the gateway does not translate, passed over: {preview}");
            }
        }
    }

    /// Whether a DIS PDU about `key` concerns a federation object (layer 2 of the anti-echo).
    fn owned_by_federation(&mut self, key: &DisKey) -> bool {
        let owned = self.hla_by_dis.contains_key(key);
        if owned {
            self.stats.owned_by_federation += 1;
        }
        owned
    }

    fn allocate_key(&mut self) -> ObjectKey {
        let key = ObjectKey(self.next_key);
        self.next_key += 1;
        key
    }

    /// The object class and the values of a DIS object in the federation; none if its RPR FOM has no class for it.
    fn translated(&self, state: &DisState) -> Option<(ObjectClass, AttributeValues)> {
        let legacy = &self.config.legacy;
        match (self.version, state) {
            (RprVersion::V2, DisState::Entity(pdu, _)) => {
                let class = class_of(&pdu.entity_type.into());
                Some((class, mapping::entity_attributes(pdu, legacy).encode(class)))
            }
            (RprVersion::V3, DisState::Entity(pdu, status)) => {
                let class = v3::entity::class_of(&pdu.entity_type.into())?;
                let name_of = |id| self.name_of_other(id);
                let attributes = mapping::v3::entity_attributes(pdu, *status, class, legacy, &name_of);
                Some((class, attributes.encode(class, self.config.variable_parameters)))
            }
            (RprVersion::V2, DisState::Transmitter(pdu, ..)) => {
                let values = mapping::transmitter_attributes(pdu, self.name_of(pdu.entity_id)).encode();
                Some((ObjectClass::RadioTransmitter, values))
            }
            (RprVersion::V2, DisState::Receiver(pdu, _)) => {
                let heard = DisKey::Transmitter(pdu.transmitter_entity_id, pdu.transmitter_radio_number);
                let transmitter = if pdu.transmitter_entity_id.is_none() {
                    RtiObjectId::default()
                } else {
                    self.name_of_key(&heard)
                };
                let host = self.name_of(pdu.entity_id);
                let values = mapping::receiver_attributes(pdu, host, transmitter).encode();
                Some((ObjectClass::RadioReceiver, values))
            }
            (RprVersion::V3, DisState::Transmitter(pdu, status, version)) => {
                let (attributes, _) = self.transmitter_3(pdu, *status, *version);
                Some((ObjectClass::RadioTransmitter, attributes.encode()))
            }
            (RprVersion::V3, DisState::Receiver(pdu, status)) => {
                let (attributes, _) = self.receiver_3(pdu, *status);
                Some((ObjectClass::RadioReceiver, attributes.encode()))
            }
        }
    }

    /// A transmitter of DIS in the RPR FOM 3.0, and what is lost of it.
    fn transmitter_3(
        &self,
        pdu: &Transmitter,
        status: u8,
        version: u8,
    ) -> (v3::radio::TransmitterAttributes, Vec<Loss>) {
        mapping::v3::radio::transmitter(pdu, self.name_of_other(pdu.entity_id), status, version)
    }

    /// A receiver of DIS in the RPR FOM 3.0, and what is lost of it. A transmitter the federation does not have (not
    /// heard yet, perhaps) gets the name it would be registered under, as an entity does.
    fn receiver_3(&self, pdu: &Receiver, status: u8) -> (v3::radio::ReceiverAttributes, Vec<Loss>) {
        let heard = DisKey::Transmitter(pdu.transmitter_entity_id, pdu.transmitter_radio_number);
        let transmitter = if pdu.transmitter_entity_id.is_none() {
            String::new()
        } else {
            self.known_name(&heard).map_or_else(|| heard.object_name(), str::to_owned)
        };
        mapping::v3::radio::receiver(pdu, self.name_of_other(pdu.entity_id), transmitter, status)
    }

    /// Counts an entity the federation cannot see, for want of a class; the first one of each kind is logged.
    fn count_without_class(&mut self, state: &DisState) {
        let DisState::Entity(pdu, _) = state else { return };
        let kind = pdu.entity_type.kind;
        let count = self.stats.without_class.entry(kind).or_insert(0);
        *count += 1;
        if *count == 1 {
            warn!(kind, entity = %pdu.entity_id, "the {} has no object class for the entities of this kind: they \
                are not in the federation (logged once for each kind)", self.version);
        }
    }

    /// Counts what the other side has no place for; the first of each nature is logged.
    fn count_losses(&mut self, losses: impl IntoIterator<Item = Loss>) {
        for loss in losses {
            if !self.stats.not_carried.keys().any(|known| known.is_like(&loss)) {
                warn!(
                    "the {} and DIS do not carry all that the other says: {loss} (logged once, then counted)",
                    self.version
                );
            }
            *self.stats.not_carried.entry(loss).or_insert(0) += 1;
        }
    }

    /// Counts the object names that give no DIS identifier; the first one is logged.
    fn count_unknown_names(&mut self, names: &[String]) {
        if let (0, Some(name)) = (self.stats.unknown_names, names.first()) {
            warn!(
                name,
                "an entity is named that has no DIS identifier: DIS is told that there is none (logged \
                once, then counted)"
            );
        }
        self.stats.unknown_names += names.len() as u64;
    }

    /// What a PDU says of a DIS object: it is registered, or its values that changed are sent.
    fn dis_object(&mut self, dis: DisKey, state: DisState, heard: Heard) {
        let (class, values) = match self.translated(&state) {
            Some((class, values)) => (Some(class), values),
            None => (None, AttributeValues::new()),
        };
        if let (RprVersion::V3, Some(class), DisState::Entity(pdu, status)) = (self.version, class, &state) {
            self.count_losses(loss::of_entity_state(pdu, *status, class, &self.config.legacy));
        }
        let radio_losses = match (self.version, &state) {
            (RprVersion::V3, DisState::Transmitter(pdu, status, version)) => {
                self.transmitter_3(pdu, *status, *version).1
            }
            (RprVersion::V3, DisState::Receiver(pdu, status)) => self.receiver_3(pdu, *status).1,
            _ => Vec::new(),
        };
        self.count_losses(radio_losses);
        let known = self.dis_objects.get(&dis).map(|object| object.class);
        if known.is_some_and(|known| known != class) {
            // The entity changed type to another class: a new object of the right class.
            self.delete_dis_object(dis, heard.at);
        }
        if self.dis_objects.contains_key(&dis) {
            self.update_dis_object(dis, state, values, heard);
        } else {
            self.new_dis_object(dis, class, state, values, heard);
        }
    }

    /// Records a new DIS object and registers it.
    fn new_dis_object(
        &mut self,
        dis: DisKey,
        class: Option<ObjectClass>,
        state: DisState,
        values: AttributeValues,
        heard: Heard,
    ) {
        if class.is_none() {
            self.count_without_class(&state);
        }
        let key = self.allocate_key();
        let name = dis.object_name();
        debug!(dis = ?dis, class = ?class, name, "new DIS object");
        self.dis_by_key.insert(key, dis);
        self.dis_by_name.insert(name.clone(), dis);
        self.dis_objects.insert(
            dis,
            DisObject {
                key,
                class,
                name,
                state,
                last_heard: heard,
                sent: values,
                registered: false,
                refused: false,
                object: None,
            },
        );
        self.register(dis, self.tag(&heard));
    }

    /// Asks the federation to register a DIS object with every value it has, when the link is up and the object
    /// has a class.
    fn register(&mut self, dis: DisKey, tag: Bytes) {
        if !self.hla_up {
            return;
        }
        let Some(object) = self.dis_objects.get_mut(&dis) else { return };
        let Some(class) = object.class else { return };
        object.registered = true;
        self.stats.registered += 1;
        let command = HlaCommand::Register {
            key: object.key,
            class,
            name: object.name.clone(),
            values: object.sent.clone(),
            tag,
        };
        self.outputs.push(Output::Hla(command));
    }

    /// Sends the values of a known DIS object that changed.
    fn update_dis_object(&mut self, dis: DisKey, state: DisState, values: AttributeValues, heard: Heard) {
        let hla_up = self.hla_up;
        let tag = self.tag(&heard);
        let Some(object) = self.dis_objects.get_mut(&dis) else { return };
        object.state = state;
        object.last_heard = heard;
        let changed: AttributeValues =
            values.into_iter().filter(|(name, value)| object.sent.get(name) != Some(value)).collect();
        object.sent.extend(changed.clone());
        if !object.registered {
            // Not registered in this session (the federation was away, or refused it): try again, with
            // every value.
            self.register(dis, tag);
            return;
        }
        if changed.is_empty() {
            return;
        }
        if hla_up {
            self.stats.updates += 1;
            self.outputs.push(Output::Hla(HlaCommand::Update { key: object.key, values: changed, tag }));
        }
    }

    /// Deletes a DIS object from the federation; a federation object that used its DIS identifier may now
    /// go to DIS.
    fn delete_dis_object(&mut self, dis: DisKey, at: Moment) {
        let Some(object) = self.dis_objects.remove(&dis) else { return };
        self.dis_by_key.remove(&object.key);
        self.dis_by_name.remove(&object.name);
        if let Some(handle) = &object.object {
            self.dis_by_object.remove(handle);
        }
        if object.registered && self.hla_up {
            self.outputs.push(Output::Hla(HlaCommand::Delete { key: object.key }));
        }
        self.settle_conflict(dis, at);
    }

    /// Gives a DIS identifier that nobody uses any more to the first federation object that wanted it.
    fn settle_conflict(&mut self, dis: DisKey, at: Moment) {
        if self.dis_objects.contains_key(&dis) || self.hla_by_dis.contains_key(&dis) {
            return;
        }
        let waiting = self
            .hla_objects
            .iter()
            .find(|(_, object)| object.conflict && object.dis == Some(dis))
            .map(|(handle, _)| handle.clone());
        let Some(handle) = waiting else { return };
        if let Some(object) = self.hla_objects.get_mut(&handle) {
            info!(name = object.name, dis = ?dis, "conflict settled: the federation object now goes to DIS");
            object.conflict = false;
        }
        self.hla_by_dis.insert(dis, handle.clone());
        let timestamp = self.now_timestamp(at);
        self.send_federation_object(&handle, timestamp, at);
    }

    fn entity_state(&mut self, pdu: EntityState, status: u8, heard: Heard) {
        let dis = DisKey::Entity(pdu.entity_id);
        if self.owned_by_federation(&dis) {
            return;
        }
        if pdu.appearance & crate::dis::appearance::DEACTIVATED != 0 {
            if self.dis_objects.contains_key(&dis) {
                debug!(entity = %pdu.entity_id, "DIS entity deactivated");
                self.stats.deactivated += 1;
                self.delete_dis_object(dis, heard.at);
            }
            return;
        }
        self.dis_object(dis, DisState::Entity(Box::new(pdu), status), heard);
    }

    fn entity_state_update(&mut self, pdu: &EntityStateUpdate, heard: Heard) {
        let dis = DisKey::Entity(pdu.entity_id);
        if self.owned_by_federation(&dis) {
            return;
        }
        let Some(DisState::Entity(state, status)) = self.dis_objects.get(&dis).map(|object| &object.state)
        else {
            // Without the type, the entity cannot be registered: wait for its Entity State.
            self.stats.switched_off += 1;
            return;
        };
        if pdu.appearance & crate::dis::appearance::DEACTIVATED != 0 {
            debug!(entity = %pdu.entity_id, "DIS entity deactivated");
            self.stats.deactivated += 1;
            self.delete_dis_object(dis, heard.at);
            return;
        }
        let updated = EntityState {
            velocity: pdu.velocity,
            location: pdu.location,
            orientation: pdu.orientation,
            appearance: pdu.appearance,
            variable_parameters: pdu.variable_parameters.clone(),
            ..(**state).clone()
        };
        let status = *status;
        self.dis_object(dis, DisState::Entity(Box::new(updated), status), heard);
    }

    /// The name of an entity in the federation: a DIS object's, a federation object's, or none.
    fn name_of(&self, id: EntityId) -> RtiObjectId {
        if id.is_none() {
            return RtiObjectId::default();
        }
        self.name_of_key(&DisKey::Entity(id))
    }

    /// The name of an object in the federation: a DIS object's, a federation object's, or none.
    fn name_of_key(&self, key: &DisKey) -> RtiObjectId {
        self.known_name(key).map(RtiObjectId::new).unwrap_or_default()
    }

    /// The name of a DIS object that is in the federation, or of a federation object.
    fn known_name(&self, key: &DisKey) -> Option<&str> {
        if let Some(object) = self.dis_objects.get(key) {
            return object.class.map(|_| object.name.as_str());
        }
        let handle = self.hla_by_dis.get(key)?;
        self.hla_objects.get(handle).map(|object| object.name.as_str())
    }

    /// The name of an entity that another one mentions, in the RPR FOM 3.0. An entity the federation does not have
    /// (not heard yet, perhaps) gets the name it would be registered under: no name would mean that there is none.
    fn name_of_other(&self, id: EntityId) -> String {
        if id.is_none() {
            return String::new();
        }
        let key = DisKey::Entity(id);
        self.known_name(&key).map_or_else(|| key.object_name(), str::to_owned)
    }

    /// The DIS identity of a named object of the federation (or of the gateway).
    fn key_of_name(&self, name: &str) -> Option<DisKey> {
        if name.is_empty() {
            return None;
        }
        if let Some(object) = self.hla_by_name.get(name).and_then(|handle| self.hla_objects.get(handle)) {
            // An object in conflict (or brought from DIS by another gateway) does not speak for its DIS
            // identifier.
            return if object.conflict || object.from_gateway { None } else { object.dis };
        }
        if let Some(key) = self.dis_by_name.get(name) {
            return Some(*key);
        }
        DisKey::from_object_name(name)
    }

    fn id_of(&self, name: &str) -> EntityId {
        self.key_of_name(name).map(|key| key.entity()).unwrap_or(EntityId::NONE)
    }

    /// The DIS identifier of an entity that an object or an interaction of the RPR FOM 3.0 names: that of a known
    /// object, or the one the name itself gives when it is as [`DisKey::object_name`] makes them for an entity.
    /// Another name gives none, and is added to `unknown`.
    fn id_of_other(&self, name: &str, unknown: &RefCell<Vec<String>>) -> Option<EntityId> {
        if let Some(DisKey::Entity(id)) = self.key_of_name(name) {
            return Some(id);
        }
        // An object that does not speak for its identifier is known all the same.
        let known = self.hla_by_name.get(name).and_then(|handle| self.hla_objects.get(handle));
        if !name.is_empty() && known.is_none_or(|object| object.dis.is_none()) {
            unknown.borrow_mut().push(name.to_owned());
        }
        None
    }

    fn send_interaction(&mut self, class: InteractionClass, values: ParameterValues, tag: Bytes) {
        if self.hla_up {
            self.stats.interactions_out += 1;
            self.outputs.push(Output::Hla(HlaCommand::Send { class, values, tag }));
        }
    }

    fn fire(&mut self, pdu: &Fire, status: u8, tag: Bytes) {
        if self.owned_by_federation(&DisKey::Entity(pdu.firing)) {
            return;
        }
        let (class, values) = match self.version {
            RprVersion::V2 => {
                let fire = mapping::weapon_fire(pdu, &|id| self.name_of(id));
                (InteractionClass::WeaponFire, fire.encode())
            }
            RprVersion::V3 => {
                let fire = mapping::v3::warfare::fire(pdu, status, &|id| self.name_of_other(id));
                self.count_losses(loss::of_fire(status));
                fire.encode()
            }
        };
        self.send_interaction(class, values, tag);
    }

    fn detonation(&mut self, pdu: &Detonation, status: u8, tag: Bytes) {
        if !self.explosion_of_dis(pdu, status) && self.owned_by_federation(&DisKey::Entity(pdu.firing)) {
            return;
        }
        let (class, values) = match self.version {
            RprVersion::V2 => {
                let detonation = mapping::munition_detonation(pdu, &|id| self.name_of(id));
                (InteractionClass::MunitionDetonation, detonation.encode())
            }
            RprVersion::V3 => {
                let name_of = |id| self.name_of_other(id);
                let detonation = mapping::v3::warfare::detonation(pdu, status, &name_of);
                self.count_losses(loss::of_detonation(pdu, status));
                detonation.encode(self.config.variable_parameters)
            }
        };
        self.send_interaction(class, values, tag);
    }

    /// Whether a Detonation PDU is, on the RPR FOM 3.0, an explosion of an entity that is not of the federation. Its
    /// simulation says it, whatever the source: what an entity of the federation destroys is news to it (IEEE
    /// 1278.1-2012, 5.4.4). The RPR FOM 2.0 has no `Explosion`, and keeps the rule of the munitions.
    fn explosion_of_dis(&self, pdu: &Detonation, status: u8) -> bool {
        let exploded = if pdu.target.is_none() { pdu.munition } else { pdu.target };
        self.version == RprVersion::V3
            && mapping::v3::warfare::detonation_indicator(status) == 2
            && !exploded.is_none()
            && !self.hla_by_dis.contains_key(&DisKey::Entity(exploded))
    }

    fn transmitter(&mut self, pdu: Transmitter, status: u8, version: u8, heard: Heard) {
        let dis = DisKey::Transmitter(pdu.entity_id, pdu.radio_number);
        if !self.owned_by_federation(&dis) {
            self.dis_object(dis, DisState::Transmitter(Box::new(pdu), status, version), heard);
        }
    }

    fn receiver(&mut self, pdu: Receiver, status: u8, heard: Heard) {
        let dis = DisKey::Receiver(pdu.entity_id, pdu.radio_number);
        if !self.owned_by_federation(&dis) {
            self.dis_object(dis, DisState::Receiver(pdu, status), heard);
        }
    }

    fn signal(&mut self, pdu: &Signal, status: u8, tag: Bytes) {
        let dis = DisKey::Transmitter(pdu.entity_id, pdu.radio_number);
        if self.owned_by_federation(&dis) {
            return;
        }
        let transmitter =
            self.dis_objects.get(&dis).map(|object| object.name.clone()).unwrap_or_else(|| dis.object_name());
        match mapping::radio_signal(pdu, RtiObjectId::new(&transmitter)) {
            Ok(signal) => {
                let values = match self.version {
                    RprVersion::V2 => signal.encode(),
                    RprVersion::V3 => {
                        self.count_losses(mapping::v3::radio::of_signal(pdu, status));
                        v3::radio::signal_values(&signal)
                    }
                };
                self.send_interaction(signal.class(), values, tag);
            }
            Err(error) => {
                self.stats.malformed += 1;
                debug!(transmitter, "signal not translated: {error}");
            }
        }
    }

    // ---- the federation in ----

    /// An event of the federation. Events that arrive while the link is down belong to a lost session and
    /// are dropped.
    pub fn on_hla(&mut self, event: HlaEvent, at: Moment) {
        if !self.hla_up {
            return;
        }
        match event {
            HlaEvent::Registered { key, object, name } => self.registered(key, object, name),
            HlaEvent::RegistrationFailed { key, reason } => {
                let Some(dis) = self.dis_by_key.get(&key).copied() else { return };
                let Some(object) = self.dis_objects.get_mut(&dis) else { return };
                if !object.refused {
                    warn!(dis = ?dis, "the federation refused to register a DIS object (tried again at its next PDU): {reason}");
                }
                object.refused = true;
                object.registered = false;
            }
            HlaEvent::Discovered { object, class, name } => self.discovered(object, class, name),
            HlaEvent::OtherGateway { object } => self.other_gateway(object.as_ref()),
            HlaEvent::Reflected { object, values, tag } => self.reflected(object, values, &tag, at),
            HlaEvent::Removed { object } => {
                if self.hla_objects.contains_key(&object) {
                    self.stats.removed += 1;
                    self.leave_dis(&object, at);
                    self.forget_federation_object(&object, at);
                }
            }
            HlaEvent::Received { class, values, tag } => self.received(class, &values, &tag, at),
            HlaEvent::ProvideUpdate { object, attributes } => self.provide_update(&object, &attributes, at),
        }
    }

    fn registered(&mut self, key: ObjectKey, handle: ObjectInstanceHandle, name: String) {
        let Some(dis) = self.dis_by_key.get(&key).copied() else { return };
        let Some(object) = self.dis_objects.get_mut(&dis) else { return };
        if !object.registered {
            // The answer to a registration of a session that is gone.
            return;
        }
        object.refused = false;
        if object.name != name {
            self.dis_by_name.remove(&object.name);
            self.dis_by_name.insert(name.clone(), dis);
            object.name = name;
        }
        object.object = Some(handle.clone());
        self.dis_by_object.insert(handle, dis);
    }

    /// What a gateway produced, known by its federate type (RPR FOM 3.0): never sent to DIS.
    fn other_gateway(&mut self, object: Option<&ObjectInstanceHandle>) {
        let Some(handle) = object else {
            self.stats.from_other_gateways += 1;
            return;
        };
        let Some(object) = self.hla_objects.get_mut(handle) else { return };
        if !object.from_gateway {
            debug!(name = object.name, "federation object of a gateway: not sent to DIS");
            self.stats.from_other_gateways += 1;
            object.from_gateway = true;
        }
    }

    fn discovered(&mut self, object: ObjectInstanceHandle, class: ObjectClass, name: String) {
        if self.dis_by_object.contains_key(&object) {
            return;
        }
        let kind = if class.is_a(ObjectClass::RadioTransmitter) {
            Kind::Transmitter
        } else if class.is_a(ObjectClass::RadioReceiver) {
            Kind::Receiver
        } else if class.is_entity() {
            Kind::Entity
        } else {
            return;
        };
        let wanted = match kind {
            Kind::Entity => self.config.translate.entities,
            Kind::Transmitter | Kind::Receiver => self.config.translate.radio,
        };
        if !wanted || !self.config.translate.hla_to_dis {
            return;
        }
        self.stats.discovered += 1;
        debug!(object = ?object, class = %class, name, "federation object discovered");
        self.hla_by_name.insert(name.clone(), object.clone());
        self.hla_objects.insert(
            object.clone(),
            HlaObject {
                kind,
                class,
                name,
                values: AttributeValues::new(),
                dis: None,
                conflict: false,
                stream_tag: None,
                from_gateway: false,
                spatial_at: None,
                sent_at: None,
            },
        );
        self.outputs.push(Output::Hla(HlaCommand::RequestUpdate { object, class }));
    }

    fn reflected(&mut self, handle: ObjectInstanceHandle, values: AttributeValues, tag: &[u8], at: Moment) {
        let relay = self.config.translate.relay_other_gateways;
        let marked = self.version == RprVersion::V2 && is_gateway_tag(tag);
        let Some(object) = self.hla_objects.get_mut(&handle) else { return };
        if marked && !relay {
            // A gateway brought it from DIS (perhaps this very network): never sent back to DIS.
            if !object.from_gateway {
                debug!(
                    name = object.name,
                    "federation object brought from DIS by a gateway: not sent to DIS"
                );
                self.stats.from_other_gateways += 1;
                object.from_gateway = true;
            }
            return;
        }
        if values.contains_key(&attr::SPATIAL) {
            object.spatial_at = Some(at.now);
        }
        let kind = object.kind;
        if self.version == RprVersion::V3 {
            // Counted as the values arrive, not at each PDU made of them.
            self.stats.unreadable_values += unreadable(kind, &values) as u64;
        }
        object.values.extend(values);
        let version = self.version;
        let dis = match kind {
            Kind::Entity => {
                let identifier = object.values.get(&attr::ENTITY_IDENTIFIER);
                let identifier = identifier.and_then(|octets| from_bytes::<EntityIdentifier>(octets).ok());
                identifier.map(|id| DisKey::Entity(id.into()))
            }
            Kind::Transmitter => {
                let (stream_tag, host, radio) = match version {
                    RprVersion::V2 => {
                        let (attributes, _) = TransmitterAttributes::decode(&object.values);
                        (attributes.stream_tag, attributes.host_entity, attributes.radio_index)
                    }
                    RprVersion::V3 => {
                        let (attributes, _) = v3::radio::TransmitterAttributes::decode(&object.values);
                        (attributes.stream_tag, attributes.host_entity, attributes.radio_index)
                    }
                };
                if let Some(tag) = stream_tag
                    && object.stream_tag != Some(tag)
                {
                    if let Some(previous) = object.stream_tag.replace(tag) {
                        self.hla_by_stream.remove(&previous);
                        self.hla_sharing_stream.remove(&(previous, handle.clone()));
                    }
                    self.hla_by_stream.insert(tag, handle.clone());
                    self.hla_sharing_stream.insert((tag, handle.clone()));
                }
                host.zip(radio).map(|(id, radio)| DisKey::Transmitter(id.into(), radio))
            }
            Kind::Receiver => {
                let (host, radio) = match version {
                    RprVersion::V2 => {
                        let (attributes, _) = ReceiverAttributes::decode(&object.values);
                        (attributes.host_entity, attributes.radio_index)
                    }
                    RprVersion::V3 => {
                        let (attributes, _) = v3::radio::ReceiverAttributes::decode(&object.values);
                        (attributes.host_entity, attributes.radio_index)
                    }
                };
                host.zip(radio).map(|(id, radio)| DisKey::Receiver(id.into(), radio))
            }
        };
        let Some(dis) = dis else { return };
        let mut released = None;
        if object.dis != Some(dis)
            && let Some(previous) = object.dis.replace(dis)
            && self.hla_by_dis.get(&previous) == Some(&handle)
        {
            self.hla_by_dis.remove(&previous);
            released = Some(previous);
        }
        let taken_by_other = self.hla_by_dis.get(&dis).is_some_and(|owner| owner != &handle);
        let conflict = self.dis_objects.contains_key(&dis) || taken_by_other;
        let Some(object) = self.hla_objects.get_mut(&handle) else { return };
        if conflict {
            if !object.conflict {
                warn!(name = object.name, dis = ?dis, "a federation object uses the DIS identifier of another object: \
                    not sent to DIS while the other one lives");
                self.stats.conflicts += 1;
                object.conflict = true;
            }
        } else {
            object.conflict = false;
            self.hla_by_dis.insert(dis, handle.clone());
            let timestamp = self.timestamp_of_tag(tag, at);
            self.send_federation_object(&handle, timestamp, at);
        }
        if let Some(previous) = released {
            self.settle_conflict(previous, at);
        }
    }

    fn forget_federation_object(&mut self, handle: &ObjectInstanceHandle, at: Moment) {
        let Some(object) = self.hla_objects.remove(handle) else { return };
        if self.hla_by_name.get(&object.name) == Some(handle) {
            self.hla_by_name.remove(&object.name);
        }
        if let Some(tag) = object.stream_tag
            && self.hla_by_stream.get(&tag) == Some(handle)
        {
            self.hla_by_stream.remove(&tag);
        }
        if let Some(tag) = object.stream_tag {
            self.hla_sharing_stream.remove(&(tag, handle.clone()));
        }
        if let Some(dis) = object.dis
            && self.hla_by_dis.get(&dis) == Some(handle)
        {
            self.hla_by_dis.remove(&dis);
            self.settle_conflict(dis, at);
        }
    }

    /// The PDU of a federation object at `at`: its position extrapolated from the last `Spatial` it reported.
    fn federation_pdu(&self, object: &HlaObject, at: Moment, leaving: bool) -> Option<ForDis> {
        let elapsed = object.spatial_at.map(|since| at.now.saturating_duration_since(since));
        let body = match object.kind {
            Kind::Entity if self.version == RprVersion::V3 => {
                let (mut attributes, issues) = v3::entity::EntityAttributes::decode(&object.values);
                if !issues.is_empty() {
                    debug!(name = object.name, ?issues, "unreadable attribute values");
                }
                if let (Some(spatial), Some(elapsed)) = (&mut attributes.spatial, elapsed) {
                    *spatial = extrapolated_variant(spatial, elapsed);
                }
                let unknown = RefCell::default();
                let id_of = |name: &str| self.id_of_other(name, &unknown);
                let (state, status) = mapping::v3::entity_state(&attributes, object.class, leaving, &id_of)?;
                let parameters = attributes.variable_parameters.unwrap_or_default();
                return Some(ForDis {
                    body: Body::EntityState(state),
                    status,
                    losses: loss::unlisted_parameters(&parameters).collect(),
                    unknown_names: unknown.into_inner(),
                });
            }
            Kind::Entity => {
                let (mut attributes, issues) = EntityAttributes::decode(&object.values);
                if !issues.is_empty() {
                    debug!(name = object.name, ?issues, "unreadable attribute values");
                }
                if let (Some(spatial), Some(elapsed)) = (&mut attributes.spatial, elapsed) {
                    *spatial = extrapolated(spatial, elapsed, extrapolate);
                }
                mapping::entity_state(&attributes, leaving).map(Body::EntityState)
            }
            Kind::Transmitter if self.version == RprVersion::V3 => {
                let (mut attributes, _) = v3::radio::TransmitterAttributes::decode(&object.values);
                if leaving {
                    attributes.status = Some(0);
                }
                let version = self.config.output_version;
                let (mut pdu, status) = mapping::v3::radio::transmitter_to_dis(&attributes, version)?;
                // DIS 6 has no variable records.
                let mut losses = Vec::new();
                if self.config.output_version < 7 && !pdu.variable_parameters.is_empty() {
                    pdu.variable_parameters.clear();
                    losses.push(Loss::HighFidelityInDis6);
                }
                let body = Body::Transmitter(pdu);
                return Some(ForDis { body, status, losses, unknown_names: Vec::new() });
            }
            Kind::Receiver if self.version == RprVersion::V3 => {
                let (mut attributes, _) = v3::radio::ReceiverAttributes::decode(&object.values);
                if leaving {
                    attributes.status = Some(0);
                }
                let heard = self.transmitter_heard(attributes.transmitter.as_deref());
                let (pdu, status) = mapping::v3::radio::receiver_to_dis(&attributes, heard)?;
                let body = Body::Receiver(pdu);
                return Some(ForDis { body, status, losses: Vec::new(), unknown_names: Vec::new() });
            }
            Kind::Transmitter => {
                let (mut attributes, _) = TransmitterAttributes::decode(&object.values);
                if leaving {
                    attributes.status = Some(0);
                }
                mapping::transmitter_pdu(&attributes).map(Body::Transmitter)
            }
            Kind::Receiver => {
                let (mut attributes, _) = ReceiverAttributes::decode(&object.values);
                if leaving {
                    attributes.status = Some(0);
                }
                let heard = self.transmitter_heard(attributes.transmitter.as_ref().map(RtiObjectId::as_str));
                mapping::receiver_pdu(&attributes, heard).map(Body::Receiver)
            }
        };
        body.map(ForDis::whole)
    }

    /// The entity and radio number of the transmitter a receiver names.
    fn transmitter_heard(&self, name: Option<&str>) -> (EntityId, u16) {
        match name.and_then(|name| self.key_of_name(name)) {
            Some(DisKey::Transmitter(entity, radio)) => (entity, radio),
            _ => (EntityId::NONE, 0),
        }
    }

    /// Sends a federation object to DIS; whether a PDU went.
    fn send_federation_object(&mut self, handle: &ObjectInstanceHandle, timestamp: u32, at: Moment) -> bool {
        let Some(object) = self.hla_objects.get(handle) else { return false };
        if object.conflict || object.from_gateway || object.dis.is_none() {
            return false;
        }
        let Some(made) = self.federation_pdu(object, at, false) else { return false };
        self.send_made(made, timestamp, at);
        if let Some(object) = self.hla_objects.get_mut(handle) {
            object.sent_at = Some(at.now);
        }
        true
    }

    /// A federation object leaves DIS: a last PDU says so, if it was ever sent.
    fn leave_dis(&mut self, handle: &ObjectInstanceHandle, at: Moment) {
        let Some(object) = self.hla_objects.get(handle) else { return };
        if object.sent_at.is_none() || object.conflict || object.from_gateway {
            return;
        }
        if let Some(made) = self.federation_pdu(object, at, true) {
            let timestamp = self.now_timestamp(at);
            self.send_made(made, timestamp, at);
        }
    }

    fn received(&mut self, class: InteractionClass, values: &ParameterValues, tag: &[u8], at: Moment) {
        self.stats.interactions_in += 1;
        let translate = &self.config.translate;
        let radio = translate.radio;
        let wanted = translate.hla_to_dis
            && match class {
                InteractionClass::WeaponFire
                | InteractionClass::ExpendableFire
                | InteractionClass::MunitionDetonation
                | InteractionClass::ExpendableBurst
                | InteractionClass::Explosion => translate.warfare,
                InteractionClass::EncodedAudioRadioSignal
                | InteractionClass::RawBinaryRadioSignal
                | InteractionClass::ApplicationSpecificRadioSignal
                | InteractionClass::DatabaseIndexRadioSignal => radio,
            };
        if !wanted {
            return;
        }
        let marked = self.version == RprVersion::V2 && is_gateway_tag(tag);
        if marked && !self.config.translate.relay_other_gateways {
            // A gateway brought it from DIS: it is on DIS already (perhaps this very network).
            self.stats.from_other_gateways += 1;
            return;
        }
        let timestamp = self.timestamp_of_tag(tag, at);
        if self.version == RprVersion::V3 {
            match v3::radio::signal_of(class, values) {
                Some((signal, issues)) => {
                    self.stats.unreadable_values += issues.len() as u64;
                    self.received_signal_3(&signal, timestamp, at);
                }
                None => self.received_warfare_3(class, values, timestamp, at),
            }
            return;
        }
        let body = match class {
            InteractionClass::WeaponFire => {
                let (fire, issues) = WeaponFire::decode(values);
                self.stats.unreadable_values += issues.len() as u64;
                if self.is_dis_object(fire.firing_object.as_str()) {
                    // An event of a DIS entity: it is on DIS already.
                    self.stats.owned_by_federation += 1;
                    return;
                }
                Body::Fire(mapping::fire_pdu(&fire, &|name| self.id_of(name.as_str())))
            }
            InteractionClass::MunitionDetonation => {
                let (detonation, issues) = MunitionDetonation::decode(values);
                self.stats.unreadable_values += issues.len() as u64;
                if self.is_dis_object(detonation.firing_object.as_str()) {
                    self.stats.owned_by_federation += 1;
                    return;
                }
                Body::Detonation(mapping::detonation_pdu(&detonation, &|name| self.id_of(name.as_str())))
            }
            _ => {
                let Some((signal, issues)) = RadioSignal::decode(class, values) else { return };
                self.stats.unreadable_values += issues.len() as u64;
                let Some(&transmitter) = self.signal_transmitters(&signal).first() else {
                    debug!(class = %class, "radio signal of an unknown transmitter, not sent to DIS");
                    return;
                };
                match mapping::signal_pdu(&signal, transmitter) {
                    Ok(pdu) => Body::Signal(pdu),
                    Err(error) => {
                        self.stats.encode_errors += 1;
                        debug!("radio signal not sent to DIS: {error}");
                        return;
                    }
                }
            }
        };
        self.send_made(ForDis::whole(body), timestamp, at);
    }

    /// A radio signal of the RPR FOM 3.0: one Signal PDU for each transmitter it goes out from.
    fn received_signal_3(&mut self, signal: &RadioSignal, timestamp: u32, at: Moment) {
        let transmitters = self.signal_transmitters(signal);
        if transmitters.is_empty() {
            debug!(class = %signal.class(), "radio signal of an unknown transmitter, not sent to DIS");
        }
        for transmitter in transmitters {
            match mapping::signal_pdu(signal, transmitter) {
                Ok(pdu) => {
                    self.count_losses(mapping::v3::radio::of_received_signal(signal));
                    self.send_made(ForDis::whole(Body::Signal(pdu)), timestamp, at);
                }
                Err(error) => {
                    self.stats.encode_errors += 1;
                    debug!("radio signal not sent to DIS: {error}");
                }
            }
        }
    }

    /// A fire or a detonation of the RPR FOM 3.0.
    fn received_warfare_3(
        &mut self,
        class: InteractionClass,
        values: &ParameterValues,
        timestamp: u32,
        at: Moment,
    ) {
        let unknown = RefCell::default();
        let id_of = |name: &str| self.id_of_other(name, &unknown);
        let issuer = |name: &str| match self.key_of_name(name) {
            Some(DisKey::Entity(id)) => Some(id),
            _ => None,
        };
        // The entity whose event it is, then the PDU: none if that entity is one of DIS. An explosion is about what
        // exploded: an object of the federation is news to DIS whoever caused it.
        let mut losses = Vec::new();
        let (unreadable, made) = if let Some((fire, issues)) = v3::warfare::Fire::decode(class, values) {
            let made = (!self.is_dis_object(&fire.firing_object)).then(|| {
                let (pdu, status) = mapping::v3::warfare::fire_to_dis(&fire, &id_of, &issuer);
                (Body::Fire(pdu), status)
            });
            (issues.len(), made)
        } else if let Some((detonation, issues)) = v3::warfare::Detonation::decode(class, values) {
            let (firing, exploded) = match &detonation.detonated {
                Detonated::Munition { firing_object, .. } => (firing_object, None),
                Detonated::Expendable { launching_object, .. } => (launching_object, None),
                Detonated::Explosion { source_object, exploded_object, .. } => {
                    (source_object, Some(exploded_object))
                }
            };
            let ours = exploded.is_some_and(|name| self.is_federation_object(name));
            let made = (ours || !self.is_dis_object(firing)).then(|| {
                let (pdu, status) = mapping::v3::warfare::detonation_to_dis(&detonation, &id_of, &issuer);
                (Body::Detonation(pdu), status)
            });
            losses.extend(loss::unlisted_parameters(&detonation.variable_parameters));
            (issues.len(), made)
        } else {
            return;
        };
        let unknown_names = unknown.into_inner();
        self.stats.unreadable_values += unreadable as u64;
        let Some((mut body, status)) = made else {
            // An event of a DIS entity: it is on DIS already.
            self.stats.owned_by_federation += 1;
            return;
        };
        // DIS 6 has no status to say that it is an explosion: its descriptor would be read as that of a munition.
        if self.config.output_version < 7
            && mapping::v3::warfare::detonation_indicator(status) == 2
            && let Body::Detonation(pdu) = &mut body
        {
            let alone =
                MunitionDescriptor { munition_type: pdu.descriptor.munition_type, ..Default::default() };
            if pdu.descriptor != alone {
                pdu.descriptor = alone;
                losses.push(Loss::ExplosionInDis6);
            }
        }
        self.send_made(ForDis { body, status, losses, unknown_names }, timestamp, at);
    }

    /// Whether a name is that of a DIS entity, or of a federation object that cannot speak for its DIS
    /// identifier: its events are not sent to DIS, where they are already or would be under another's identifier.
    fn is_dis_object(&self, name: &str) -> bool {
        if name.is_empty() {
            return false;
        }
        if let Some(object) = self.hla_by_name.get(name).and_then(|h| self.hla_objects.get(h)) {
            return object.conflict || object.from_gateway;
        }
        self.dis_by_name.contains_key(name)
            || DisKey::from_object_name(name).is_some_and(|key| self.dis_objects.contains_key(&key))
    }

    /// Whether a name is that of a federation object that speaks for its DIS identifier.
    fn is_federation_object(&self, name: &str) -> bool {
        let object = self.hla_by_name.get(name).and_then(|handle| self.hla_objects.get(handle));
        object.is_some_and(|object| !object.conflict && !object.from_gateway)
    }

    /// The DIS transmitters a federation signal goes out from: none when unknown, or when it is a DIS transmitter
    /// (whose signals are on DIS already). Only encoded audio of the RPR FOM 3.0 may have several (SISO-STD-001-2025,
    /// 7.10.1.1).
    fn signal_transmitters(&mut self, signal: &RadioSignal) -> Vec<(EntityId, u16)> {
        let keys: Vec<DisKey> = match signal {
            RadioSignal::EncodedAudio(audio) => {
                self.stream_transmitters(audio.stream_tag).unwrap_or_else(|| {
                    self.count_losses([Loss::SharedStream]);
                    Vec::new()
                })
            }
            RadioSignal::RawBinary(binary) | RadioSignal::ApplicationSpecific(binary, _) => {
                self.key_of_name(binary.transmitter.as_str()).into_iter().collect()
            }
            RadioSignal::DatabaseIndex(index) => {
                self.key_of_name(index.transmitter.as_str()).into_iter().collect()
            }
        };
        let mut transmitters = Vec::with_capacity(keys.len());
        for key in keys {
            if self.dis_objects.contains_key(&key) {
                self.stats.owned_by_federation += 1;
            } else if let DisKey::Transmitter(entity, radio) = key {
                transmitters.push((entity, radio));
            }
        }
        transmitters
    }

    /// The transmitters of an audio stream. A tag that no federation transmitter has is read as DIS makes it, from
    /// the radio's identifier. `None` when several have it and none of them says it transmits.
    fn stream_transmitters(&self, tag: u64) -> Option<Vec<DisKey>> {
        let from_tag = || {
            let (entity, radio) = mapping::from_stream_tag(tag);
            vec![DisKey::Transmitter(entity, radio)]
        };
        if self.version == RprVersion::V2 {
            return Some(
                match self.hla_by_stream.get(&tag).and_then(|handle| self.hla_objects.get(handle)) {
                    Some(object) => object.dis.into_iter().collect(),
                    None => from_tag(),
                },
            );
        }
        let mut holders = self
            .hla_sharing_stream
            .iter()
            .filter(|(held, _)| *held == tag)
            .filter_map(|(_, handle)| self.hla_objects.get(handle))
            .peekable();
        if holders.peek().is_none() {
            return Some(from_tag());
        }
        // The tag counts only while the radio transmits (7.10.1.1): those that do. The update that says so may come
        // after the audio: a radio alone with its tag sends it all the same, several that share it do not.
        let holders: Vec<&HlaObject> =
            holders.filter(|object| !object.conflict && !object.from_gateway).collect();
        let transmitting = |object: &&HlaObject| {
            let (attributes, _) = v3::radio::TransmitterAttributes::decode(&object.values);
            attributes.status == Some(2)
        };
        let any = holders.iter().any(transmitting);
        if !any && holders.len() > 1 {
            return None;
        }
        Some(
            holders
                .iter()
                .filter(|object| !any || transmitting(object))
                .filter_map(|object| object.dis)
                .collect(),
        )
    }

    fn provide_update(&mut self, handle: &ObjectInstanceHandle, attributes: &[AttributeName], at: Moment) {
        let Some(dis) = self.dis_by_object.get(handle) else { return };
        let Some(object) = self.dis_objects.get(dis) else { return };
        let values: AttributeValues = object
            .sent
            .iter()
            .filter(|(name, _)| attributes.contains(name))
            .map(|(name, value)| (*name, value.clone()))
            .collect();
        if !values.is_empty() && self.hla_up {
            self.stats.updates += 1;
            let tag = match self.version {
                RprVersion::V2 => timestamp_tag(self.now_timestamp(at)),
                RprVersion::V3 => self.tag(&object.last_heard),
            };
            self.outputs.push(Output::Hla(HlaCommand::Update { key: object.key, values, tag }));
        }
    }

    // ---- time ----

    /// The passing of time: timeouts of DIS objects, heartbeats of federation objects.
    pub fn on_tick(&mut self, at: Moment) {
        let expired: Vec<DisKey> = self
            .dis_objects
            .iter()
            .filter(|(key, object)| {
                let timeout =
                    if key.is_radio() { self.config.radio_timeout } else { self.config.entity_timeout };
                at.now.saturating_duration_since(object.last_heard.at.now) > timeout
            })
            .map(|(key, _)| *key)
            .collect();
        for key in expired {
            info!(dis = ?key, "DIS object silent for too long: deleted from the federation");
            self.stats.timed_out += 1;
            self.delete_dis_object(key, at);
        }
        let due: Vec<ObjectInstanceHandle> = self
            .hla_objects
            .iter()
            .filter(|(_, object)| {
                let period = if object.kind == Kind::Entity {
                    self.config.heartbeat
                } else {
                    self.config.radio_heartbeat
                };
                object.sent_at.is_some_and(|sent| at.now.saturating_duration_since(sent) >= period)
            })
            .map(|(handle, _)| handle.clone())
            .collect();
        let timestamp = self.now_timestamp(at);
        for handle in due {
            if self.send_federation_object(&handle, timestamp, at) {
                self.stats.heartbeats += 1;
            }
        }
    }

    // ---- DIS out ----

    fn now_timestamp(&self, at: Moment) -> u32 {
        timestamp_at(at.wall, self.config.absolute_timestamps)
    }

    /// Sends a PDU, and counts what is missing from it.
    fn send_made(&mut self, made: ForDis, timestamp: u32, at: Moment) {
        self.count_losses(made.losses);
        self.count_unknown_names(&made.unknown_names);
        self.send_pdu(&made.body, made.status, timestamp, at);
    }

    fn send_pdu(&mut self, body: &Body, status: u8, timestamp: u32, at: Moment) {
        let header = PduHeader {
            version: self.config.output_version,
            exercise: self.config.exercise,
            pdu_type: body.pdu_type(),
            family: body.family(),
            timestamp,
            length: 0,
            status,
        };
        match pdu::encode(&header, body) {
            Ok(octets) => {
                self.echo.remember(&octets, at.now);
                *self.stats.pdus_out.entry(body.pdu_type()).or_insert(0) += 1;
                self.outputs.push(Output::Dis(octets));
            }
            Err(error) => {
                self.stats.encode_errors += 1;
                debug!(pdu = pdu_type_name(body.pdu_type()), "PDU not sent: {error}");
            }
        }
    }
}

/// How many of the values reflected by an object of the RPR FOM 3.0 cannot be read.
fn unreadable(kind: Kind, values: &AttributeValues) -> usize {
    match kind {
        Kind::Entity => v3::entity::EntityAttributes::decode(values).1.len(),
        Kind::Transmitter => v3::radio::TransmitterAttributes::decode(values).1.len(),
        Kind::Receiver => v3::radio::ReceiverAttributes::decode(values).1.len(),
    }
}

/// The simulation that sent a PDU, whose clock its timestamp is.
fn sender(body: &Body) -> SimulationAddress {
    let of_event = |firing: EntityId, event: EntityId| if firing.is_none() { event } else { firing };
    let id = match body {
        Body::EntityState(pdu) => pdu.entity_id,
        Body::EntityStateUpdate(pdu) => pdu.entity_id,
        Body::Fire(pdu) => of_event(pdu.firing, pdu.event),
        Body::Detonation(pdu) => of_event(pdu.firing, pdu.event),
        Body::Transmitter(pdu) => pdu.entity_id,
        Body::Signal(pdu) => pdu.entity_id,
        Body::Receiver(pdu) => pdu.entity_id,
    };
    id.address
}

/// `Spatial` extrapolated by its dead reckoning algorithm.
fn extrapolated(
    spatial: &Spatial,
    elapsed: Duration,
    extrapolate: fn(&KinematicState, DeadReckoning, f64) -> KinematicState,
) -> Spatial {
    let algorithm = DeadReckoning::from_number(spatial.algorithm);
    if !algorithm.moves() || spatial.is_frozen {
        return *spatial;
    }
    let vector = |v: Vector32| Vector3::new(f64::from(v.x), f64::from(v.y), f64::from(v.z));
    let state = KinematicState {
        position: Vector3::new(spatial.world_location.x, spatial.world_location.y, spatial.world_location.z),
        orientation: EulerAngles {
            psi: f64::from(spatial.orientation.x),
            theta: f64::from(spatial.orientation.y),
            phi: f64::from(spatial.orientation.z),
        },
        velocity: vector(spatial.velocity),
        acceleration: vector(spatial.acceleration),
        angular_velocity: vector(spatial.angular_velocity),
    };
    let later = extrapolate(&state, algorithm, elapsed.as_secs_f64());
    let narrow = |v: Vector3| Vector32 { x: v.x as f32, y: v.y as f32, z: v.z as f32 };
    Spatial {
        world_location: WorldLocation { x: later.position.x, y: later.position.y, z: later.position.z },
        orientation: Vector32 {
            x: later.orientation.psi as f32,
            y: later.orientation.theta as f32,
            z: later.orientation.phi as f32,
        },
        velocity: narrow(later.velocity),
        ..*spatial
    }
}

/// The same in the RPR FOM 3.0. The other parameters describe the orientation it was given with: they are left out
/// when it turned.
fn extrapolated_variant(spatial: &SpatialVariant, elapsed: Duration) -> SpatialVariant {
    let motion = extrapolated(&spatial.motion, elapsed, extrapolate_in_body_axes);
    let turned = motion.orientation != spatial.motion.orientation;
    SpatialVariant { motion, other: if turned { OtherParameters::None } else { spatial.other } }
}
