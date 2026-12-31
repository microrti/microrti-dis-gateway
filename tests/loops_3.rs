//! No loop on the RPR FOM 3.0, whose user-supplied tag has no room for the mark of version 2.0: what a federate of a
//! gateway's type produces, objects and interactions, never goes to DIS.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use microrti_client::embedded::{EmbeddedRti, RtiConfig};
use microrti_client::{Bytes, CallbackFn, CallbackModel, FomModule, ResignAction};
use microrti_dis_gateway::app::AmbassadorFactory;
use microrti_dis_gateway::bridge::{HlaEvent, Stats};
use microrti_dis_gateway::config::Config;
use microrti_dis_gateway::dis::frame::{SplitOptions, split};
use microrti_dis_gateway::dis::pdu::{self, Body, Fire, Signal};
use microrti_dis_gateway::dis::wire::MunitionDescriptor;
use microrti_dis_gateway::dis::wire::{EntityId, Vec3f32, Vec3f64};
use microrti_dis_gateway::rpr::RprVersion::V3;
use microrti_dis_gateway::rpr::encoding::to_bytes;
use microrti_dis_gateway::rpr::names::test_fom_module_3;
use microrti_dis_gateway::rpr::v3::datatypes::EventIdentifier;
use microrti_dis_gateway::rpr::{InteractionClass, ParameterValues};
use tokio::net::UdpSocket;
use tokio::task::JoinHandle;

use crate::common::{Harness, Refusing, TestFederate, encode, ground_vehicle, test_fom_3_file, unique};
use crate::entities_3::{bridge, discover, entity_states, handle, start, transmitter};
use crate::fom_version::values_3;

/// A DIS network: one socket the gateways send to, which hands what one sends to the others and keeps it.
struct Network {
    socket: Arc<UdpSocket>,
    address: SocketAddr,
    members: Arc<Mutex<Vec<SocketAddr>>>,
    seen: Arc<Mutex<Vec<Body>>>,
    task: JoinHandle<()>,
}

impl Network {
    async fn new() -> Network {
        let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("bind the network"));
        let address = socket.local_addr().expect("network address");
        let members = Arc::new(Mutex::new(Vec::<SocketAddr>::new()));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (carrier, joined, kept) = (Arc::clone(&socket), Arc::clone(&members), Arc::clone(&seen));
        let task = tokio::spawn(async move {
            let mut buffer = vec![0u8; 65_536];
            while let Ok((length, from)) = carrier.recv_from(&mut buffer).await {
                for frame in &split(&buffer[..length], &SplitOptions::default()).frames {
                    if let Ok(Some(decoded)) = pdu::decode(frame) {
                        kept.lock().expect("seen").push(decoded.body);
                    }
                }
                let others: Vec<SocketAddr> = joined.lock().expect("members").clone();
                for other in others.into_iter().filter(|member| *member != from) {
                    let _ = carrier.send_to(&buffer[..length], other).await;
                }
            }
        });
        Network { socket, address, members, seen, task }
    }

    /// A gateway of this network, in `federation`.
    async fn gateway(&self, embedded: &EmbeddedRti, federation: &str, custom: fn(&mut Config)) -> Harness {
        let module = test_fom_3_file();
        let file = module.0.display().to_string();
        let address = self.address;
        let gateway = Harness::start_on(embedded.clone(), federation, |config| {
            config.dis.destinations = vec![address];
            config.hla.fom_modules = vec![file];
            custom(config);
        })
        .await;
        self.members.lock().expect("members").push(gateway.gateway);
        gateway
    }

    /// An application of the network says something: every gateway of the network hears it.
    async fn say(&self, body: &Body) {
        let members: Vec<SocketAddr> = self.members.lock().expect("members").clone();
        let octets = encode(body, 7, 1);
        for member in members {
            self.socket.send_to(&octets, member).await.expect("send");
        }
    }

    fn seen(&self) -> Vec<Body> {
        self.seen.lock().expect("seen").clone()
    }

    /// Waits for what the gateways send that `wanted` accepts.
    async fn carries(&self, what: &str, wanted: impl Fn(&Body) -> bool) {
        let deadline = tokio::time::Instant::now() + crate::common::WAIT;
        while !self.seen().iter().any(&wanted) {
            assert!(tokio::time::Instant::now() < deadline, "{what}: {:?}", self.seen());
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }
}

impl Drop for Network {
    fn drop(&mut self) {
        self.task.abort();
    }
}

const DIS_ENTITY: EntityId = EntityId::new(1, 1, 1);
const SIMULATED: EntityId = EntityId::new(5, 6, 7);
const SHOOTER: EntityId = EntityId::new(9, 9, 9);

fn fire(firing: EntityId) -> Body {
    Body::Fire(Fire {
        firing,
        target: EntityId::NONE,
        munition: EntityId::NONE,
        event: EntityId { address: firing.address, number: 9 },
        fire_mission_index: 0,
        location: Vec3f64::new(1.0, 2.0, 3.0),
        descriptor: MunitionDescriptor::default(),
        velocity: Vec3f32::default(),
        range: 0.0,
    })
}

/// An entity, a shot and a radio that speaks, from one application of DIS.
async fn speak(network: &Network) {
    network.say(&Body::EntityState(ground_vehicle(DIS_ENTITY))).await;
    network.say(&fire(DIS_ENTITY)).await;
    network.say(&Body::Transmitter(transmitter(DIS_ENTITY))).await;
    let signal = Signal {
        entity_id: DIS_ENTITY,
        radio_number: 1,
        encoding_scheme: 1,
        tdl_type: 0,
        sample_rate: 8000,
        data_length: 64,
        samples: 8,
        data: vec![7; 8],
    };
    network.say(&Body::Signal(signal)).await;
}

/// The shot another federate reports: the one the federate has heard, with another shooter.
fn shot_of_the_simulator(heard: &ParameterValues) -> ParameterValues {
    let mut values = heard.clone();
    let shooter = "dis.9.9.9".to_owned();
    values.insert("FiringObjectIdentifier", to_bytes(&shooter));
    values.insert("EventIdentifier", to_bytes(&EventIdentifier { count: 12, issuing_object: shooter }));
    values
}

fn send(federate: &TestFederate, values: &ParameterValues) {
    let handle = federate.table.interaction(InteractionClass::WeaponFire).expect("WeaponFire").clone();
    let values = federate.table.parameters_to_handles(InteractionClass::WeaponFire, values);
    federate.call(|rti| rti.send_interaction(&handle, &values, &Bytes::new()));
}

fn is_entity(id: EntityId) -> impl Fn(&Body) -> bool {
    move |body| matches!(body, Body::EntityState(state) if state.entity_id == id)
}

fn is_shot(id: EntityId) -> impl Fn(&Body) -> bool {
    move |body| matches!(body, Body::Fire(fire) if fire.firing == id)
}

fn of_the_dis_entity(body: &Body) -> bool {
    match body {
        Body::EntityState(state) => state.entity_id == DIS_ENTITY,
        Body::Fire(fire) => fire.firing == DIS_ENTITY,
        Body::Transmitter(transmitter) => transmitter.entity_id == DIS_ENTITY,
        Body::Signal(signal) => signal.entity_id == DIS_ENTITY,
        _ => false,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn four_gateways_on_two_networks_do_not_loop() {
    let embedded = EmbeddedRti::new(RtiConfig::default());
    let federation = unique("loops");
    let (first, second) = (Network::new().await, Network::new().await);
    let a1 = first.gateway(&embedded, &federation, |_| {}).await;
    let a2 = first.gateway(&embedded, &federation, |_| {}).await;
    let b1 = second.gateway(&embedded, &federation, |_| {}).await;
    let b2 = second.gateway(&embedded, &federation, |_| {}).await;
    // It joins after the gateways, which learn its type then.
    let simulator = TestFederate::join_as(embedded.ambassador(), &federation, V3, "simulator");

    speak(&first).await;
    // The federation has all of it, from each gateway of the network.
    let heard = simulator.received(InteractionClass::WeaponFire).expect("the shot is in the federation");

    let (class, values) = values_3(&ground_vehicle(SIMULATED));
    simulator.register(class, &values);
    send(&simulator, &shot_of_the_simulator(&heard));
    for network in [&first, &second] {
        network.carries("the entity of the simulator", is_entity(SIMULATED)).await;
        network.carries("the shot of the simulator", is_shot(SHOOTER)).await;
    }
    let mut stopped = Vec::new();
    for gateway in [a1, a2, b1, b2] {
        stopped.push(gateway.stop().await);
    }
    // Nothing of the DIS entity has gone to DIS, neither back nor to the other network.
    for network in [&first, &second] {
        let sent = network.seen();
        assert!(!sent.iter().any(of_the_dis_entity), "{sent:?}");
    }
    for stats in &stopped {
        assert!(stats.from_other_gateways >= 1, "{stats}");
        assert!(Stats::total(&stats.pdus_out) < 40, "{stats}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_relay_one_gateway_per_network_brings_one_network_to_the_other() {
    let embedded = EmbeddedRti::new(RtiConfig::default());
    let federation = unique("relay");
    let (first, second) = (Network::new().await, Network::new().await);
    let relay: fn(&mut Config) = |config| config.translate.relay_other_gateways = true;
    let a = first.gateway(&embedded, &federation, relay).await;
    let b = second.gateway(&embedded, &federation, relay).await;
    speak(&first).await;
    second.carries("the entity", is_entity(DIS_ENTITY)).await;
    second.carries("the shot", is_shot(DIS_ENTITY)).await;
    second
        .carries("the radio", |body| matches!(body, Body::Transmitter(t) if t.entity_id == DIS_ENTITY))
        .await;
    second.carries("the signal", |body| matches!(body, Body::Signal(s) if s.entity_id == DIS_ENTITY)).await;
    a.stop().await;
    b.stop().await;
    let sent = first.seen();
    assert!(!sent.iter().any(of_the_dis_entity), "back to where it came from: {sent:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_a_federate_of_a_gateway_type_produces_never_goes_to_dis() {
    let module = test_fom_3_file();
    let file = module.0.display().to_string();
    let harness = Harness::start(|config| {
        config.hla.fom_modules = vec![file];
        config.hla.federate_type = "our-gateway".to_owned();
        config.translate.gateway_federate_types = vec!["another-gateway".to_owned()];
    })
    .await;
    let embedded = harness.embedded.clone().expect("embedded");
    // One of a type of the configuration, and one of the gateway's own type.
    let ours = TestFederate::join_as(embedded.ambassador(), &harness.federation, V3, "our-gateway");
    let gateway = TestFederate::join_as(embedded.ambassador(), &harness.federation, V3, "another-gateway");
    let simulator = TestFederate::join_as(embedded.ambassador(), &harness.federation, V3, "simulator");
    harness.send(&Body::EntityState(ground_vehicle(DIS_ENTITY)), 7).await;
    harness.send(&fire(DIS_ENTITY), 7).await;
    let heard = simulator.received(InteractionClass::WeaponFire).expect("the shot is in the federation");

    // The gateway-like federate speaks first: were it heard, it would be before the simulator.
    let (class, values) = values_3(&ground_vehicle(EntityId::new(4, 4, 4)));
    gateway.register(class, &values);
    let mut theirs = shot_of_the_simulator(&heard);
    send(&gateway, &theirs);
    let (class, values) = values_3(&ground_vehicle(EntityId::new(3, 3, 3)));
    ours.register(class, &values);
    send(&ours, &theirs);
    let (class, values) = values_3(&ground_vehicle(SIMULATED));
    simulator.register(class, &values);
    theirs.insert("FiringObjectIdentifier", to_bytes(&"dis.8.8.8".to_owned()));
    send(&simulator, &theirs);

    let mut before = Vec::new();
    let (mut entity, mut shot) = (false, false);
    while !(entity && shot) {
        let (pdu, _) = harness.receive(|_, _| true).await.expect("the simulator reaches DIS");
        entity |= is_entity(SIMULATED)(&pdu.body);
        shot |= is_shot(EntityId::new(8, 8, 8))(&pdu.body);
        before.push(pdu.body);
    }
    let (stats, after) = harness.stop_collecting().await;
    for body in before.iter().chain(after.iter().map(|pdu| &pdu.body)) {
        assert!(!is_entity(EntityId::new(4, 4, 4))(body) && !is_shot(SHOOTER)(body), "{body:?}");
        assert!(!is_entity(EntityId::new(3, 3, 3))(body), "{body:?}");
    }
    assert_eq!(stats.from_other_gateways, 4, "{stats}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_federate_that_joined_before_the_gateway_is_heard() {
    let embedded = EmbeddedRti::new(RtiConfig::default());
    let federation = unique("earlier");
    let owner = embedded.ambassador();
    owner.connect(CallbackFn::new(|_| Ok(())), CallbackModel::Immediate).expect("connect");
    let module = FomModule::content("Loops.xml", test_fom_module_3());
    owner.create_federation_execution_with_modules(&federation, &[module]).expect("create");
    let simulator = TestFederate::join_as(embedded.ambassador(), &federation, V3, "simulator");
    let file = test_fom_3_file();
    let modules = vec![file.0.display().to_string()];
    let harness = Harness::start_on(embedded, &federation, |config| config.hla.fom_modules = modules).await;
    let (class, values) = values_3(&ground_vehicle(SIMULATED));
    simulator.register(class, &values);
    harness.receive(|pdu, _| is_entity(SIMULATED)(&pdu.body)).await.expect("the simulator reaches DIS");
    harness.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_of_a_federate_whose_type_is_unknown_goes_to_dis_and_what_is_dropped_is_counted() {
    let embedded = EmbeddedRti::new(RtiConfig::default());
    let factory: AmbassadorFactory = Refusing::factory(
        &embedded,
        Arc::new(|request| {
            request.contains("RequestInstanceAttributeValueUpdate").then_some("RTIinternalError")
        }),
    );
    let module = test_fom_3_file();
    let file = module.0.display().to_string();
    let harness = Harness::start_with(factory, Some(embedded.clone()), |config| {
        config.hla.fom_modules = vec![file];
    })
    .await;
    // It joins after the gateway, which cannot ask for its type.
    let unknown = TestFederate::join_as(embedded.ambassador(), &harness.federation, V3, "simulator");
    harness.send(&Body::EntityState(ground_vehicle(DIS_ENTITY)), 7).await;
    harness.send(&fire(DIS_ENTITY), 7).await;
    let heard = unknown.received(InteractionClass::WeaponFire).expect("the shot is in the federation");
    let (class, values) = values_3(&ground_vehicle(SIMULATED));
    unknown.register(class, &values);
    // More than the gateway holds: the oldest go.
    let shot = shot_of_the_simulator(&heard);
    for _ in 0..300 {
        send(&unknown, &shot);
    }
    harness.counted("the oldest are dropped", |stats| stats.held_dropped >= 44).await;
    // Its object leaves: what was held of it is dropped too.
    let held = harness.counters.snapshot().held_dropped;
    unknown.call(|rti| rti.resign_federation_execution(ResignAction::DeleteObjectsThenDivest));
    harness.counted("the values of the object are dropped", |stats| stats.held_dropped > held).await;
    let (stats, sent) = harness.stop_collecting().await;
    assert!(sent.is_empty(), "{sent:?}");
    assert_eq!(stats.from_other_gateways, 0, "{stats}");
}

/// Should the type of the producer of an object the core already sends be that of a gateway, it stops sending it.
#[test]
fn an_object_that_turns_out_to_be_of_a_gateway_is_no_longer_sent() {
    let at = start();
    let mut core = bridge();
    let (class, values) = values_3(&ground_vehicle(SIMULATED));
    discover(&mut core, 1, class, &values, Bytes::new(), at);
    assert_eq!(entity_states(&mut core).len(), 1);
    core.on_hla(HlaEvent::OtherGateway { object: Some(handle(1)) }, at);
    core.on_tick(at.after(Duration::from_secs(6)));
    assert_eq!(entity_states(&mut core).len(), 0);
    assert_eq!(core.stats().from_other_gateways, 1);
}
