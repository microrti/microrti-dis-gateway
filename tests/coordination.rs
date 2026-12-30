//! What a federation asks of all its federates: synchronization points, saves and restorations. The gateway
//! must keep nobody waiting, and lose nothing in silence while the RTI refuses its services.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use microrti_client::embedded::{EmbeddedRti, RtiConfig};
use microrti_client::{
    Bytes, Callback, CallbackFn, CallbackModel, LogicalTime, LogicalTimeInterval, ResignAction,
    RestoreFailureReason, SaveFailureReason, WeakRtiAmbassador,
};
use microrti_dis_gateway::app::{AmbassadorFactory, Gateway, join_options};
use microrti_dis_gateway::bridge::{HlaCommand, ObjectKey};
use microrti_dis_gateway::dis::appearance::DEACTIVATED;
use microrti_dis_gateway::dis::pdu::{Body, Fire, Marking};
use microrti_dis_gateway::dis::wire::{EntityId, EntityType, MunitionDescriptor, Vec3f32, Vec3f64};
use microrti_dis_gateway::hla::{Federate, FederateCounters, FromHla};
use microrti_dis_gateway::rpr::{AttributeValues, InteractionClass, ObjectClass, ParameterValues, attr};
use tokio::sync::mpsc::unbounded_channel;

use crate::common::{
    Harness, Refusing, TestFederate, WAIT, config, counted, ground_vehicle, test_fom, test_fom_file, unique,
};
use crate::entities::aircraft;

fn fire(firing: EntityId) -> Fire {
    Fire {
        firing,
        target: EntityId::NONE,
        munition: EntityId::NONE,
        event: EntityId::new(8, 1, 77),
        fire_mission_index: 0,
        location: Vec3f64::new(4_006_740.0, -3_362_050.0, 3_637_870.0),
        descriptor: MunitionDescriptor {
            munition_type: EntityType {
                kind: 2,
                domain: 1,
                country: 225,
                category: 2,
                subcategory: 2,
                specific: 1,
                extra: 0,
            },
            warhead: 1000,
            fuse: 1000,
            quantity: 1,
            rate: 0,
        },
        velocity: Vec3f32::new(0.0, 900.0, 0.0),
        range: 3000.0,
    }
}

/// A federation execution with nobody in it.
fn federation(embedded: &EmbeddedRti) -> String {
    let name = unique("coordination");
    tokio::task::block_in_place(|| {
        let creator = embedded.ambassador();
        creator.connect(CallbackFn::new(|_| Ok(())), CallbackModel::Immediate).expect("connect");
        creator.create_federation_execution_with_modules(&name, &[test_fom()]).expect("create");
        creator.disconnect().expect("disconnect");
    });
    name
}

/// Starts a save at the request of `federate`, up to its instruction to save (4.20), which it leaves without
/// an answer: the save lasts until [`end_save`].
fn begin_save(federate: &TestFederate, label: &str) {
    federate.call(|rti| rti.request_federation_save(label));
    instructed_to_save(federate);
}

fn instructed_to_save(federate: &TestFederate) {
    federate
        .wait_for(|callback| matches!(callback, Callback::InitiateFederateSave { .. }).then_some(()))
        .expect("the federate is instructed to save");
}

/// Reports a save as done and waits for the outcome of the federation (4.23).
fn end_save(federate: &TestFederate) -> Result<(), SaveFailureReason> {
    federate.call(|rti| rti.federate_save_begun().and_then(|()| rti.federate_save_complete()));
    save_outcome(federate)
}

fn save_outcome(federate: &TestFederate) -> Result<(), SaveFailureReason> {
    federate
        .wait_for(|callback| match callback {
            Callback::FederationSaved => Some(Ok(())),
            Callback::FederationNotSaved { reason } => Some(Err(*reason)),
            _ => None,
        })
        .expect("the federation save ends")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_synchronization_point_is_achieved_at_once() {
    let harness = Harness::start(|_| {}).await;
    let federate = harness.federate();
    federate.register_point("ReadyToRun");
    federate.call(|rti| rti.synchronization_point_achieved("ReadyToRun", true));
    assert_eq!(federate.synchronized("ReadyToRun"), Some(0), "the gateway achieved it, successfully");
    let stats = harness.counters.snapshot();
    assert_eq!((stats.points_achieved, stats.failed_services), (1, 0), "{stats:?}");
    harness.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn points_announced_before_the_gateway_joins_are_achieved_too() {
    let embedded = EmbeddedRti::new(RtiConfig::default());
    let name = federation(&embedded);
    let federate = TestFederate::join(embedded.ambassador(), &name);
    federate.register_point("Populated");
    federate.register_point("Published");
    // The gateway joins while both are pending, and enters their synchronization sets (4.16).
    let harness = Harness::start_on(embedded, &name, |_| {}).await;
    harness.counted("both points", |stats| stats.points_achieved == 2).await;
    federate.call(|rti| {
        rti.synchronization_point_achieved("Populated", true)?;
        rti.synchronization_point_achieved("Published", true)
    });
    assert_eq!(federate.synchronized("Populated"), Some(0));
    assert_eq!(federate.synchronized("Published"), Some(0));
    harness.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_federation_save_fails_at_once_instead_of_never_ending() {
    let harness = Harness::start(|_| {}).await;
    let federate = harness.federate();
    begin_save(&federate, "S");
    assert_eq!(end_save(&federate), Err(SaveFailureReason::FederateReportedFailureDuringSave));
    let stats = harness.counters.snapshot();
    assert_eq!((stats.saves_declined, stats.failed_services), (1, 0), "{stats:?}");
    // The federation goes on, the gateway with it.
    harness.send(&Body::EntityState(ground_vehicle(EntityId::new(8, 1, 1))), 7).await;
    federate.discovered("dis.8.1.1").expect("the gateway still brings DIS into the federation");
    harness.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_federation_save_at_a_logical_time_fails_too() {
    let harness = Harness::start(|_| {}).await;
    let federate = harness.federate();
    federate.call(|rti| rti.enable_time_regulation(LogicalTimeInterval::Float64(1.0)));
    federate
        .wait_for(|callback| matches!(callback, Callback::TimeRegulationEnabled { .. }).then_some(()))
        .expect("time regulating");
    federate.call(|rti| rti.enable_time_constrained());
    federate
        .wait_for(|callback| matches!(callback, Callback::TimeConstrainedEnabled { .. }).then_some(()))
        .expect("time constrained");
    let time = LogicalTime::Float64(10.0);
    federate.call(|rti| {
        rti.request_federation_save_with_time("S", time)?;
        rti.time_advance_request(time)
    });
    federate
        .wait_for(|callback| matches!(callback, Callback::InitiateFederateSaveWithTime { .. }).then_some(()))
        .expect("the federate is instructed to save at its time");
    assert_eq!(end_save(&federate), Err(SaveFailureReason::FederateReportedFailureDuringSave));
    assert_eq!(harness.counters.snapshot().saves_declined, 1);
    harness.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_dis_sends_during_a_save_reaches_the_federation_after_it() {
    let embedded = EmbeddedRti::new(RtiConfig::default());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&requests);
    let factory = Refusing::factory(
        &embedded,
        Arc::new(move |name| {
            seen.lock().unwrap().push(name.to_owned());
            None
        }),
    );
    let harness =
        Harness::start_with(factory, Some(embedded), |config| config.timing.entity_timeout = 600.0).await;
    let federate = harness.federate();
    let (staying, leaving, coming) = (EntityId::new(8, 2, 1), EntityId::new(8, 2, 2), EntityId::new(8, 2, 3));
    harness.send(&Body::EntityState(ground_vehicle(staying)), 7).await;
    harness.send(&Body::EntityState(ground_vehicle(leaving)), 7).await;
    let (staying_object, class) = federate.discovered("dis.8.2.1").expect("discovered");
    let (leaving_object, _) = federate.discovered("dis.8.2.2").expect("discovered");
    harness.counted("the first commands are carried out", |stats| stats.waiting == 0).await;

    begin_save(&federate, "S");
    harness.counted("the save is declined", |stats| stats.saves_declined == 1).await;
    requests.lock().unwrap().clear();
    // The save lasts as long as this federate does not answer. Meanwhile an entity changes several times,
    // another appears and fires, a third leaves.
    let mut state = ground_vehicle(staying);
    for marking in ["LEAVING", "MOVING", "ARRIVED"] {
        state.marking = Marking::ascii(marking);
        harness.send(&Body::EntityState(state.clone()), 7).await;
    }
    harness.send(&Body::EntityState(ground_vehicle(coming)), 7).await;
    harness.send(&Body::Fire(fire(coming)), 7).await;
    let mut state = ground_vehicle(leaving);
    state.appearance |= DEACTIVATED;
    harness.send(&Body::EntityState(state), 7).await;
    harness.counted("the commands wait", |stats| stats.waiting >= 5).await;
    assert!(requests.lock().unwrap().is_empty(), "nothing is asked of the RTI before the end (4.20)");
    assert_eq!(end_save(&federate), Err(SaveFailureReason::FederateReportedFailureDuringSave));

    federate
        .wait_for(|callback| match callback {
            Callback::ReflectAttributeValues { object_instance, attribute_values, .. }
                if *object_instance == staying_object =>
            {
                let values = federate.table.to_names(class, attribute_values);
                values.get(&attr::MARKING)?.windows(7).any(|octets| octets == b"ARRIVED").then_some(())
            }
            _ => None,
        })
        .expect("the last marking");
    federate.discovered("dis.8.2.3").expect("the entity that appeared");
    federate.received(InteractionClass::WeaponFire).expect("its fire");
    federate
        .wait_for(|callback| match callback {
            Callback::RemoveObjectInstance { object_instance, .. } if *object_instance == leaving_object => {
                Some(())
            }
            _ => None,
        })
        .expect("the entity that left");
    let stats = harness.counters.snapshot();
    assert_eq!((stats.failed_services, stats.interactions_dropped), (0, 0), "{stats:?}");
    assert!(stats.deferred >= 5, "{stats:?}");
    harness.stop().await;
}

/// What the RTI refuses before its callback has told the gateway why.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn services_refused_before_the_gateway_is_told_of_a_save_are_tried_again() {
    for (request, refusals) in [
        ("PublishObjectClassAttributesRequest", 2),
        ("SubscribeInteractionClassRequest", 2),
        ("ReserveObjectInstanceNameRequest", 2),
        ("RegisterObjectInstanceWithNameRequest", 2),
        ("UpdateAttributeValuesRequest", 3),
    ] {
        let embedded = EmbeddedRti::new(RtiConfig::default());
        let factory = Refusing::factory(&embedded, Refusing::first(refusals, request, "SaveInProgress"));
        let harness = Harness::start_with(factory, Some(embedded), |_| {}).await;
        let federate = harness.federate();
        harness.send(&Body::EntityState(ground_vehicle(EntityId::new(8, 3, 1))), 7).await;
        let (object, class) = federate.discovered("dis.8.3.1").expect("registered under its name");
        federate.reflected_with(&object, class, attr::SPATIAL).expect(request);
        let stats = harness.counters.snapshot();
        assert_eq!((stats.failed_services, stats.joins_deferred), (0, 0), "{request}: {stats:?}");
        harness.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_service_refused_for_good_is_counted() {
    let embedded = EmbeddedRti::new(RtiConfig::default());
    let refusal = Refusing::first(1, "SendInteractionRequest", "RTIinternalError");
    let factory = Refusing::factory(&embedded, refusal);
    let harness = Harness::start_with(factory, Some(embedded), |_| {}).await;
    let federate = harness.federate();
    let shooter = EntityId::new(8, 4, 1);
    harness.send(&Body::EntityState(ground_vehicle(shooter)), 7).await;
    federate.discovered("dis.8.4.1").expect("discovered");
    harness.send(&Body::Fire(fire(shooter)), 7).await;
    harness.counted("the failure", |stats| stats.failed_services == 1).await;
    assert_eq!(harness.counters.snapshot().deferred, 0, "it is not tried again");
    harness.stop().await;
}

/// A save begins between the announcement of a point and the answer of the gateway (4.17.5).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_point_the_rti_refuses_during_a_save_is_achieved_after_it() {
    let embedded = EmbeddedRti::new(RtiConfig::default());
    let refused = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&refused);
    let factory = Refusing::factory(
        &embedded,
        Arc::new(move |name| {
            let first = name == "SynchronizationPointAchievedRequest" && !seen.swap(true, Ordering::SeqCst);
            first.then_some("SaveInProgress")
        }),
    );
    let harness = Harness::start_with(factory, Some(embedded), |_| {}).await;
    let federate = harness.federate();
    federate.register_point("ReadyToRun");
    federate.call(|rti| rti.synchronization_point_achieved("ReadyToRun", true));
    begin_save(&federate, "S");
    assert!(end_save(&federate).is_err());
    assert_eq!(federate.synchronized("ReadyToRun"), Some(0));
    assert!(refused.load(Ordering::SeqCst), "the RTI refused the first answer");
    let stats = harness.counters.snapshot();
    assert_eq!((stats.points_achieved, stats.failed_services), (1, 0), "{stats:?}");
    harness.stop().await;
}

/// The gateway starts while nobody can join (4.11.5): it waits, and works after.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_gateway_joins_when_a_save_in_progress_is_over() {
    let embedded = EmbeddedRti::new(RtiConfig::default());
    let name = federation(&embedded);
    let federate = TestFederate::join(embedded.ambassador(), &name);
    begin_save(&federate, "S");
    let (harness, ended) = start_when_nobody_can_join(&embedded, &name, || end_save(&federate)).await;
    assert_eq!(ended, Ok(()), "the gateway has no part in this save");
    assert_eq!(harness.counters.snapshot().saves_declined, 0);
    harness.send(&Body::EntityState(ground_vehicle(EntityId::new(8, 5, 1))), 7).await;
    federate.discovered("dis.8.5.1").expect("the gateway works");
    harness.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_gateway_joins_when_a_restoration_in_progress_is_over() {
    let embedded = EmbeddedRti::new(RtiConfig::default());
    let name = federation(&embedded);
    let federate = TestFederate::join(embedded.ambassador(), &name);
    begin_save(&federate, "S");
    assert_eq!(end_save(&federate), Ok(()));
    begin_restoration(&federate, "S");
    let (harness, restored) =
        start_when_nobody_can_join(&embedded, &name, || end_restoration(&federate)).await;
    assert_eq!(restored, Ok(()), "the gateway has no part in this restoration");
    harness.send(&Body::EntityState(ground_vehicle(EntityId::new(8, 5, 2))), 7).await;
    federate.discovered("dis.8.5.2").expect("the gateway works");
    harness.stop().await;
}

/// Starts a gateway, ends what keeps it from joining with `end` once it has been refused, and waits for it.
async fn start_when_nobody_can_join<T>(
    embedded: &EmbeddedRti,
    federation: &str,
    end: impl FnOnce() -> T,
) -> (Harness, T) {
    let counters = FederateCounters::default();
    let rti = embedded.clone();
    let factory: AmbassadorFactory = Arc::new(move || rti.ambassador());
    let federation = federation.to_owned();
    let starting = tokio::spawn(Harness::start_counting(factory, None, counters.clone(), move |config| {
        config.hla.federation = federation;
    }));
    counted(&counters, "the RTI refuses the gateway", |stats| stats.joins_deferred >= 1).await;
    assert!(!starting.is_finished(), "the gateway waits");
    let ended = end();
    let harness = tokio::time::timeout(WAIT, starting).await.expect("the gateway joins").expect("started");
    (harness, ended)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_gateway_that_waits_to_join_can_be_given_up() {
    let embedded = EmbeddedRti::new(RtiConfig::default());
    let name = federation(&embedded);
    let federate = TestFederate::join(embedded.ambassador(), &name);
    begin_save(&federate, "S");
    let made: Arc<Mutex<Option<WeakRtiAmbassador>>> = Arc::default();
    let (rti, slot) = (embedded.clone(), Arc::clone(&made));
    let factory: AmbassadorFactory = Arc::new(move || {
        let ambassador = rti.ambassador();
        *slot.lock().unwrap() = Some(ambassador.downgrade());
        ambassador
    });
    let fom = test_fom_file();
    let mut config = config(&name, &fom, "127.0.0.1:9".parse().unwrap());
    config.hla.federate_name = unique("impatient");
    let counters = FederateCounters::default();
    let starting = tokio::spawn(Gateway::start_counting(config, factory, counters.clone()));
    counted(&counters, "the RTI refuses the gateway", |stats| stats.joins_deferred >= 1).await;
    starting.abort();
    let ambassador = made.lock().unwrap().take().expect("an ambassador");
    let deadline = std::time::Instant::now() + WAIT;
    while ambassador.upgrade().is_some() {
        assert!(std::time::Instant::now() < deadline, "the thread that joins never ends");
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert_eq!(end_save(&federate), Ok(()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_gateway_stops_during_a_save_with_commands_waiting() {
    let harness = Harness::start(|_| {}).await;
    let federate = harness.federate();
    harness.send(&Body::EntityState(ground_vehicle(EntityId::new(8, 6, 1))), 7).await;
    let (object, _) = federate.discovered("dis.8.6.1").expect("discovered");
    begin_save(&federate, "S");
    harness.counted("the save is declined", |stats| stats.saves_declined == 1).await;
    harness.send(&Body::EntityState(ground_vehicle(EntityId::new(8, 6, 2))), 7).await;
    harness.counted("a command waits", |stats| stats.waiting >= 1).await;
    let counters = harness.counters.clone();
    harness.stop().await;
    let stats = counters.snapshot();
    assert_eq!((stats.waiting, stats.failed_services), (0, 0), "{stats:?}");
    assert!(end_save(&federate).is_err());
    federate
        .wait_for(|callback| match callback {
            Callback::RemoveObjectInstance { object_instance, .. } if *object_instance == object => Some(()),
            _ => None,
        })
        .expect("the gateway resigned, its objects with it");
}

/// Goes back to a save at the request of `federate`, up to its instruction to restore (4.30).
fn begin_restoration(federate: &TestFederate, label: &str) {
    federate.call(|rti| rti.request_federation_restore(label));
    federate
        .wait_for(|callback| match callback {
            Callback::RequestFederationRestoreSucceeded { .. } => Some(true),
            Callback::RequestFederationRestoreFailed { .. } => Some(false),
            _ => None,
        })
        .filter(|granted| *granted)
        .expect("the RTI can restore the save");
    federate
        .wait_for(|callback| matches!(callback, Callback::InitiateFederateRestore { .. }).then_some(()))
        .expect("the federate is instructed to restore");
}

/// Reports a restoration as done and waits for the outcome of the federation (4.32).
fn end_restoration(federate: &TestFederate) -> Result<(), RestoreFailureReason> {
    federate.call(|rti| rti.federate_restore_complete());
    federate
        .wait_for(|callback| match callback {
            Callback::FederationRestored => Some(Ok(())),
            Callback::FederationNotRestored { reason } => Some(Err(*reason)),
            _ => None,
        })
        .expect("the restoration ends")
}

/// A federation saved with a federate of the gateway's type, which could save, is restored with the gateway
/// in its place.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_restoration_fails_at_once_and_the_gateway_starts_over() {
    let embedded = EmbeddedRti::new(RtiConfig::default());
    let name = federation(&embedded);
    let gateway_name = unique("gateway");
    let federate = TestFederate::join(embedded.ambassador(), &name);
    let lost_report = federate.call(|rti| {
        let class =
            rti.get_interaction_class_handle("HLAmanager.HLAfederate.HLAreport.HLAreportFederateLost")?;
        rti.subscribe_interaction_class(&class).map(|()| class)
    });
    let stand_in = tokio::task::block_in_place(|| {
        let rti = embedded.ambassador();
        let own = rti.downgrade();
        let saves = CallbackFn::new(move |callback: Callback| {
            if let (Callback::InitiateFederateSave { .. }, Some(rti)) = (callback, own.upgrade()) {
                rti.federate_save_begun().and_then(|()| rti.federate_save_complete()).expect("save");
            }
            Ok(())
        });
        rti.connect(saves, CallbackModel::Immediate).expect("connect");
        rti.join_federation_execution_with_name(&gateway_name, "microrti-dis-gateway", &name).expect("join");
        let class = federate.table.class(ObjectClass::Aircraft).expect("the class");
        rti.publish_object_class_attributes(
            class,
            &federate.table.attributes_of_class(ObjectClass::Aircraft),
        )
        .expect("publish");
        rti.register_object_instance(class).expect("register an object that will be saved");
        rti
    });
    let saved_object = federate
        .wait_for(|callback| match callback {
            Callback::DiscoverObjectInstance { object_instance, .. } => Some(object_instance.clone()),
            _ => None,
        })
        .expect("discovered");
    begin_save(&federate, "S");
    assert_eq!(end_save(&federate), Ok(()));
    tokio::task::block_in_place(|| {
        stand_in.resign_federation_execution(ResignAction::DeleteObjectsThenDivest).expect("resign");
        stand_in.disconnect().expect("disconnect");
    });

    let harness = Harness::start_on(embedded.clone(), &name, |config| {
        config.hla.federate_name = gateway_name;
        // The FOM of the federation execution must stay the one it was saved with.
        config.hla.create_federation = false;
        config.hla.fom_modules.clear();
        config.hla.reconnect_interval = 0.1;
        config.timing.entity_timeout = 600.0;
    })
    .await;
    harness.send(&Body::EntityState(ground_vehicle(EntityId::new(8, 7, 1))), 7).await;
    federate.discovered("dis.8.7.1").expect("discovered");
    federate.register(ObjectClass::Aircraft, &aircraft(0.0).encode(ObjectClass::Aircraft));
    let aircraft_state = |pdu: &Body, gone: bool| match pdu {
        Body::EntityState(s) => {
            s.entity_id == EntityId::new(5, 6, 7) && (s.appearance & DEACTIVATED != 0) == gone
        }
        _ => false,
    };
    harness.receive(|pdu, _| aircraft_state(&pdu.body, false)).await.expect("the aircraft reaches DIS");

    begin_restoration(&federate, "S");
    assert_eq!(end_restoration(&federate), Err(RestoreFailureReason::FederateReportedFailureDuringRestore));
    assert_eq!(harness.counters.snapshot().restorations_declined, 1);
    harness
        .receive(|pdu, _| aircraft_state(&pdu.body, true))
        .await
        .expect("the entities of before the restoration leave DIS");

    // The RTI had gone back to the saved state, where the gateway has the object of the federate it replaced:
    // it goes with the gateway, which resigns: the federation does not hear of a lost federate (4.1.6).
    let mut lost = false;
    federate
        .wait_for(|callback| match callback {
            Callback::ReceiveInteraction { interaction_class, .. } if *interaction_class == lost_report => {
                lost = true;
                None
            }
            Callback::RemoveObjectInstance { object_instance, .. } if *object_instance == saved_object => {
                Some(())
            }
            _ => None,
        })
        .expect("the gateway leaves nothing behind");
    assert!(!lost, "the gateway resigned");
    // The state of the first federate is undefined too (4.31.3): another one looks.
    let next = TestFederate::join(embedded.ambassador(), &name);
    next.discovered("dis.8.7.1").expect("the DIS entity is registered again");
    next.register(ObjectClass::Aircraft, &aircraft(0.0).encode(ObjectClass::Aircraft));
    harness.receive(|pdu, _| aircraft_state(&pdu.body, false)).await.expect("the federation reaches DIS");
    let stats = harness.stop().await;
    assert_eq!(stats.registered, 2, "one registration in each session");
}

/// Interactions cannot be merged: beyond a number, those that wait for the RTI are dropped and counted.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn interactions_too_many_to_wait_are_dropped_and_counted() {
    const SENT: u64 = 10_050;
    let embedded = EmbeddedRti::new(RtiConfig::default());
    let name = federation(&embedded);
    let federate = TestFederate::join(embedded.ambassador(), &name);
    let fom = test_fom_file();
    let options = join_options(&config(&name, &fom, "127.0.0.1:9".parse().unwrap()));
    let (events, mut incoming) = unbounded_channel();
    let counters = FederateCounters::default();
    let gateway = tokio::task::block_in_place(|| {
        Federate::start_counting(embedded.ambassador(), &options, events, counters.clone())
    })
    .expect("start the federate");
    begin_save(&federate, "S");
    counted(&counters, "the save is declined", |stats| stats.saves_declined == 1).await;
    for number in 0..SENT {
        let mut values = ParameterValues::new();
        values.insert("AudioData", Bytes::copy_from_slice(&number.to_be_bytes()));
        gateway.send(HlaCommand::Send {
            class: InteractionClass::EncodedAudioRadioSignal,
            values,
            tag: Bytes::new(),
        });
    }
    // A deleted object says nothing more, and what comes after the interactions still counts.
    let key = ObjectKey(1);
    gateway.send(HlaCommand::Register {
        key,
        class: ObjectClass::Aircraft,
        name: "dis.8.8.1".to_owned(),
        values: AttributeValues::new(),
        tag: Bytes::new(),
    });
    gateway.send(HlaCommand::Update { key, values: AttributeValues::new(), tag: Bytes::new() });
    gateway.send(HlaCommand::Delete { key });
    // Three commands more, of which the deletion makes the update useless.
    counted(&counters, "the rest is dropped", |stats| stats.waiting + stats.interactions_dropped == SENT + 2)
        .await;
    let dropped = counters.snapshot().interactions_dropped;
    assert!((SENT - 10_001..=SENT - 10_000).contains(&dropped), "{dropped} dropped");
    assert!(end_save(&federate).is_err());
    let mut received = 0;
    while received < SENT - dropped {
        let values = federate.received(InteractionClass::EncodedAudioRadioSignal).expect("an interaction");
        assert_eq!(values["AudioData"][..], received.to_be_bytes(), "in order, the oldest kept");
        received += 1;
    }
    let (object, _) = federate.discovered("dis.8.8.1").expect("the object is registered");
    federate
        .wait_for(|callback| match callback {
            Callback::RemoveObjectInstance { object_instance, .. } if *object_instance == object => Some(()),
            _ => None,
        })
        .expect("then deleted");
    assert_eq!(counters.snapshot().failed_services, 0);
    tokio::task::block_in_place(|| gateway.stop(false)).expect("stop");
    incoming.close();
    while let Some(message) = incoming.recv().await {
        assert!(matches!(message, FromHla::Event(_)), "{message:?}");
    }
}
