//! The gateway against the `microrti` server over the Federate Protocol (TCP), as it is deployed.

use std::sync::{Arc, Mutex};

use microrti::{RtiServer, ServerSettings, TransportKind};
use microrti_client::{CallbackFn, CallbackModel, RtiAmbassador, RtiConfiguration};
use microrti_dis_gateway::app::AmbassadorFactory;
use microrti_dis_gateway::dis::appearance::DEACTIVATED;
use microrti_dis_gateway::dis::pdu::Body;
use microrti_dis_gateway::dis::wire::EntityId;
use microrti_dis_gateway::rpr::ObjectClass;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;

use crate::common::{Harness, TestFederate, ground_vehicle, test_fom};
use crate::entities::aircraft;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_gateway_works_through_a_real_rti_server() {
    let server =
        tokio::task::block_in_place(|| RtiServer::start(ServerSettings::loopback(&[TransportKind::Tcp])))
            .expect("start the RTI server");
    let address = server.local_endpoint(TransportKind::Tcp).expect("a TCP listener");
    let factory: AmbassadorFactory = Arc::new(RtiAmbassador::new);
    let rti_address = address.clone();
    let harness = Harness::start_with(factory, None, move |config| config.hla.rti = rti_address).await;

    // A federate of the test, also over TCP.
    let configuration = RtiConfiguration::new().with_rti_address(address);
    let federate = TestFederate::join_with(RtiAmbassador::new(), &harness.federation, Some(&configuration));

    harness.send(&Body::EntityState(ground_vehicle(EntityId::new(6, 6, 6))), 7).await;
    federate.discovered("dis.6.6.6").expect("the DIS entity reaches the federation through the server");
    federate.register(ObjectClass::Aircraft, &aircraft(10.0).encode(ObjectClass::Aircraft));
    harness
        .receive(|pdu, _| matches!(&pdu.body, Body::EntityState(s) if s.entity_id == EntityId::new(5, 6, 7)))
        .await
        .expect("the federation entity reaches DIS through the server");
    let stats = harness.stop().await;
    assert_eq!(stats.registered, 1);
    tokio::task::block_in_place(|| {
        drop(federate);
        drop(server);
    });
}

/// A TCP relay with an address that stays while the RTI behind it changes. Without an RTI it closes the
/// connections it accepts.
struct Relay {
    address: String,
    target: Arc<Mutex<Option<String>>>,
    links: Arc<Mutex<JoinSet<()>>>,
}

impl Relay {
    async fn start(target: &str) -> Relay {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind the relay");
        let address = format!("tcp://{}", listener.local_addr().expect("relay address"));
        let relay = Relay {
            address,
            target: Arc::new(Mutex::new(Some(target.to_owned()))),
            links: Arc::new(Mutex::new(JoinSet::new())),
        };
        let (target, links) = (Arc::clone(&relay.target), Arc::clone(&relay.links));
        tokio::spawn(async move {
            while let Ok((mut federate, _)) = listener.accept().await {
                let Some(rti) = target.lock().unwrap().clone() else { continue };
                links.lock().unwrap().spawn(async move {
                    let Ok(mut rti) = TcpStream::connect(rti.trim_start_matches("tcp://")).await else {
                        return;
                    };
                    let _ = tokio::io::copy_bidirectional(&mut federate, &mut rti).await;
                });
            }
        });
        relay
    }

    /// Cuts every connection and leads the next ones to `target`.
    fn lead_to(&self, target: Option<&str>) {
        *self.target.lock().unwrap() = target.map(str::to_owned);
        self.links.lock().unwrap().abort_all();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_gateway_joins_the_next_rti_when_the_first_one_is_gone() {
    let start = || {
        let server =
            tokio::task::block_in_place(|| RtiServer::start(ServerSettings::loopback(&[TransportKind::Tcp])))
                .expect("start an RTI server");
        let address = server.local_endpoint(TransportKind::Tcp).expect("a TCP listener");
        (server, address)
    };
    let (first, first_address) = start();
    let relay = Relay::start(&first_address).await;
    let factory: AmbassadorFactory = Arc::new(RtiAmbassador::new);
    let rti_address = relay.address.clone();
    let harness = Harness::start_with(factory, None, move |config| {
        config.hla.rti = rti_address;
        // The session is given up after a second without the RTI, not after ten minutes.
        config.hla.settings = vec!["FED_TIMEOUT_RECONNECT=1".to_owned()];
        config.hla.reconnect_interval = 0.1;
        config.timing.entity_timeout = 600.0;
    })
    .await;
    let direct = RtiConfiguration::new().with_rti_address(first_address);
    let federate = TestFederate::join_with(RtiAmbassador::new(), &harness.federation, Some(&direct));
    harness.send(&Body::EntityState(ground_vehicle(EntityId::new(7, 7, 7))), 7).await;
    federate.discovered("dis.7.7.7").expect("the DIS entity is in the first federation execution");
    federate.register(ObjectClass::Aircraft, &aircraft(0.0).encode(ObjectClass::Aircraft));
    let aircraft_state = |pdu: &Body, gone: bool| match pdu {
        Body::EntityState(s) => {
            s.entity_id == EntityId::new(5, 6, 7) && (s.appearance & DEACTIVATED != 0) == gone
        }
        _ => false,
    };
    harness.receive(|pdu, _| aircraft_state(&pdu.body, false)).await.expect("the aircraft reaches DIS");

    relay.lead_to(None);
    harness
        .receive(|pdu, _| aircraft_state(&pdu.body, true))
        .await
        .expect("the aircraft leaves DIS with its federation");
    tokio::task::block_in_place(|| {
        drop(federate);
        drop(first);
    });

    // The next RTI, with a federate that waits for the gateway in the federation execution it created.
    let (next, next_address) = start();
    let direct = RtiConfiguration::new().with_rti_address(next_address.clone());
    tokio::task::block_in_place(|| {
        let creator = RtiAmbassador::new();
        creator
            .connect_with_configuration(CallbackFn::new(|_| Ok(())), CallbackModel::Immediate, &direct)
            .expect("connect");
        creator
            .create_federation_execution_with_modules(&harness.federation, &[test_fom()])
            .expect("create the federation execution");
        creator.disconnect().expect("disconnect");
    });
    let federate = TestFederate::join_with(RtiAmbassador::new(), &harness.federation, Some(&direct));
    relay.lead_to(Some(&next_address));
    federate.discovered("dis.7.7.7").expect("the live DIS entity is registered again");
    federate.register(ObjectClass::Aircraft, &aircraft(0.0).encode(ObjectClass::Aircraft));
    harness
        .receive(|pdu, _| aircraft_state(&pdu.body, false))
        .await
        .expect("the entities of the next federation execution reach DIS");

    let stats = harness.stop().await;
    assert_eq!(stats.registered, 2, "one registration in each federation execution");
    tokio::task::block_in_place(|| {
        drop(federate);
        drop(next);
    });
}
