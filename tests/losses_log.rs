//! What the other side has no place for is said once in the log, then only counted. An executable of its own: it
//! reads what the core logs.

use std::io::Write;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use microrti_dis_gateway::bridge::{Bridge, BridgeConfig, Moment};
use microrti_dis_gateway::dis::frame::PduHeader;
use microrti_dis_gateway::dis::pdu::{self, Body, EntityState, Marking};
use microrti_dis_gateway::dis::wire::{EntityId, EntityType};
use microrti_dis_gateway::rpr::RprVersion::V3;

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, octets: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("the log").extend_from_slice(octets);
        Ok(octets.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn datagram(state: EntityState) -> Vec<u8> {
    let body = Body::EntityState(state);
    let header = PduHeader {
        version: 7,
        exercise: 1,
        pdu_type: body.pdu_type(),
        family: body.family(),
        timestamp: 1,
        length: 0,
        status: 0,
    };
    pdu::encode(&header, &body).expect("encode")
}

#[test]
fn each_nature_of_loss_is_logged_once() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt().with_writer(move || writer.clone()).with_ansi(false).finish();
    tracing::subscriber::with_default(subscriber, || {
        let at = Moment { wall: SystemTime::now(), ..Moment::current() };
        let source: SocketAddr = "192.0.2.1:3000".parse().expect("an address");
        let mut bridge = Bridge::new(BridgeConfig::default());
        bridge.hla_connected(V3, at);
        for (number, algorithm) in [(1, 0), (2, 10), (3, 0)] {
            let mut state = EntityState {
                entity_id: EntityId::new(1, 2, number),
                entity_type: EntityType { kind: 1, domain: 1, ..EntityType::default() },
                marking: Marking::default(),
                ..EntityState::default()
            };
            state.dead_reckoning.algorithm = algorithm;
            bridge.on_datagram(&datagram(state), source, at);
        }
        assert_eq!(bridge.stats().not_carried.values().sum::<u64>(), 3);
    });
    let log = String::from_utf8(log.0.lock().expect("the log").clone()).expect("text");
    let said: Vec<&str> = log.lines().filter(|line| line.contains("do not carry all")).collect();
    assert_eq!(said.len(), 1, "{log}");
    assert!(said[0].contains("dead reckoning algorithm 0 sent as 2"), "{log}");
}
