//! The version of the RPR FOM: the gateway takes it from the federation execution it joins, each time it joins, and
//! refuses a FOM it cannot work with, leaving nothing behind.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use microrti_client::embedded::{EmbeddedRti, RtiConfig};
use microrti_client::{CallbackFn, CallbackModel, ExceptionKind, FomModule, ResignAction};
use microrti_dis_gateway::app::{AmbassadorFactory, Gateway};
use microrti_dis_gateway::dis::legacy::Legacy;
use microrti_dis_gateway::dis::mapping::v3::entity_attributes;
use microrti_dis_gateway::dis::pdu::{Body, EntityState};
use microrti_dis_gateway::dis::wire::EntityId;
use microrti_dis_gateway::rpr::RprVersion::V3;
use microrti_dis_gateway::rpr::names::{test_fom_module, test_fom_module_3};
use microrti_dis_gateway::rpr::v3::entity::{EntityAttributes, class_of};
use microrti_dis_gateway::rpr::v3::parameters::Layout;
use microrti_dis_gateway::rpr::{AttributeValues, ObjectClass, attr};

use crate::common::{
    Harness, Refusing, TempFile, TestFederate, config, ground_vehicle, test_fom_3_file, test_fom_file, unique,
};

/// What another federate of the RPR FOM 3.0 says of an entity.
pub fn values_3(state: &EntityState) -> (ObjectClass, AttributeValues) {
    let class = class_of(&state.entity_type.into()).expect("a class");
    let attributes = entity_attributes(state, 0, class, &Legacy::default(), &|_| String::new());
    (class, attributes.encode(class, Layout::Literal))
}

/// The gateway on the RPR FOM 3.0, in both directions, seen by another federate of that version.
async fn crosses_on_version_3(harness: &Harness, federate: &TestFederate, number: u16) {
    let state = ground_vehicle(EntityId::new(10, 20, number));
    harness.send(&Body::EntityState(state), 7).await;
    let name = format!("dis.10.20.{number}");
    let (object, class) = federate.discovered(&name).expect("discovered");
    assert_eq!(class, ObjectClass::GroundVehicle);
    let values = federate.reflected_with(&object, class, attr::SPATIAL).expect("reflected");
    let (attributes, issues) = EntityAttributes::decode(&values);
    assert!(issues.is_empty(), "{issues:?}");
    assert!(attributes.spatial.is_some());
    let (class, values) = values_3(&ground_vehicle(EntityId::new(5, 6, 7)));
    federate.register(class, &values);
    harness
        .receive(|pdu, _| matches!(&pdu.body, Body::EntityState(s) if s.entity_id == EntityId::new(5, 6, 7)))
        .await
        .expect("the federation entity reaches DIS");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_gateway_runs_on_the_rpr_fom_3() {
    let module = test_fom_3_file();
    let file = module.0.display().to_string();
    let harness = Harness::start(|config| config.hla.fom_modules = vec![file]).await;
    let embedded = harness.embedded.clone().expect("embedded");
    let federate = TestFederate::join_as(embedded.ambassador(), &harness.federation, V3, "test");
    crosses_on_version_3(&harness, &federate, 30).await;
    harness.stop().await;
}

/// The federation of a gateway is lost, and the one it joins again has the other version: everything it says from
/// then on is written for that version.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_gateway_follows_its_federation_from_version_2_to_version_3() {
    let embedded = EmbeddedRti::new(RtiConfig::default());
    let federation = unique("versions");
    let owner = embedded.ambassador();
    owner.connect(CallbackFn::new(|_| Ok(())), CallbackModel::Immediate).expect("connect");
    let module = |content: String| [FomModule::content("Versions.xml", content)];
    owner.create_federation_execution_with_modules(&federation, &module(test_fom_module())).expect("create");

    let (cut, closed) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let (cuts, closes) = (Arc::clone(&cut), Arc::clone(&closed));
    let factory = Refusing::factory(
        &embedded,
        Arc::new(move |request| {
            if closes.load(Ordering::SeqCst) && request.contains("Join") {
                return Some("FederationExecutionDoesNotExist");
            }
            (cuts.load(Ordering::SeqCst) && request.contains("UpdateAttributeValues"))
                .then_some("NotConnected")
        }),
    );
    let name = federation.clone();
    let harness = Harness::start_with(factory, Some(embedded.clone()), |config| {
        config.hla.federation = name;
        config.hla.create_federation = false;
        config.hla.fom_modules.clear();
        config.hla.reconnect_interval = 0.05;
        config.timing.entity_timeout = 600.0;
    })
    .await;
    let federate = TestFederate::join(embedded.ambassador(), &federation);
    let mut tank = ground_vehicle(EntityId::new(1, 1, 1));
    harness.send(&Body::EntityState(tank.clone()), 7).await;
    federate.discovered("dis.1.1.1").expect("discovered");

    // The session is lost at the next update; meanwhile the federation execution is made again on 3.0.
    closed.store(true, Ordering::SeqCst);
    cut.store(true, Ordering::SeqCst);
    tank.location.x += 1000.0;
    harness.send(&Body::EntityState(tank), 7).await;
    tokio::task::block_in_place(|| {
        federate.call(|rti| rti.resign_federation_execution(ResignAction::DeleteObjectsThenDivest));
        federate.call(|rti| rti.disconnect());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while let Err(error) = owner.destroy_federation_execution(&federation) {
            assert!(std::time::Instant::now() < deadline, "the gateway is still there: {error}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        owner
            .create_federation_execution_with_modules(&federation, &module(test_fom_module_3()))
            .expect("create again");
    });
    let federate = TestFederate::join_as(embedded.ambassador(), &federation, V3, "test");
    cut.store(false, Ordering::SeqCst);
    closed.store(false, Ordering::SeqCst);

    // The tank of DIS is registered again, as version 3.0 writes it.
    let (object, class) = federate.discovered("dis.1.1.1").expect("discovered again");
    let values = federate.reflected_with(&object, class, attr::SPATIAL).expect("reflected");
    assert!(values.keys().any(|name| name.name == "Damage"), "{values:?}");
    let (attributes, issues) = EntityAttributes::decode(&values);
    assert!(issues.is_empty(), "{issues:?}");
    assert!(attributes.spatial.is_some());
    crosses_on_version_3(&harness, &federate, 31).await;
    harness.stop().await;
}

/// A module of the names of the RPR FOM with `BaseEntity` lacking `Spatial`, which the gateway cannot work without.
fn incomplete_module() -> String {
    test_fom_module().replace("<name>Spatial</name>", "<name>Elsewhere</name>")
}

/// Starts a gateway with the modules `files`, which it must refuse, and says why it did.
async fn refusal(embedded: &EmbeddedRti, federation: &str, files: Vec<String>, create: bool) -> String {
    let factory_rti = embedded.clone();
    let factory: AmbassadorFactory = Arc::new(move || factory_rti.ambassador());
    let mut config = config(federation, &test_fom_file(), "127.0.0.1:9".parse().expect("an address"));
    config.hla.fom_modules = files;
    config.hla.create_federation = create;
    let error = Gateway::start(config, factory).await.expect_err("the gateway refuses the FOM");
    format!("{error:#}")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_fom_without_what_the_gateway_needs_is_refused_and_the_federation_created_for_it_is_gone() {
    let embedded = EmbeddedRti::new(RtiConfig::default());
    let federation = unique("incomplete");
    let module = TempFile::new("incomplete.xml", &incomplete_module());
    let reason = refusal(&embedded, &federation, vec![module.0.display().to_string()], true).await;
    assert!(reason.contains("Spatial") && reason.contains("2.0 or 3.0"), "{reason}");
    let other = embedded.ambassador();
    other.connect(CallbackFn::new(|_| Ok(())), CallbackModel::Immediate).expect("connect");
    let error = other.join_federation_execution("other", &federation).expect_err("nothing is left");
    assert_eq!(error.kind, ExceptionKind::FederationExecutionDoesNotExist);
    // The same federation execution name with the right modules works at once.
    let harness = Harness::start_on(embedded, &federation, |_| {}).await;
    harness.federate();
    harness.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_federation_on_a_fom_the_gateway_cannot_use_is_left_as_it_was() {
    let embedded = EmbeddedRti::new(RtiConfig::default());
    let federation = unique("incomplete");
    let owner = embedded.ambassador();
    owner.connect(CallbackFn::new(|_| Ok(())), CallbackModel::Immediate).expect("connect");
    let module = incomplete_module();
    owner
        .create_federation_execution_with_modules(
            &federation,
            &[FomModule::content("Incomplete.xml", module.clone())],
        )
        .expect("create");
    let file = TempFile::new("incomplete.xml", &module);
    for create in [true, false] {
        let reason = refusal(&embedded, &federation, vec![file.0.display().to_string()], create).await;
        assert!(reason.contains("Spatial"), "{reason}");
    }
    // Still there, without the gateway: its owner joins it, and destroys it once it has left.
    owner.join_federation_execution("owner", &federation).expect("join");
    owner.resign_federation_execution(ResignAction::NoAction).expect("resign");
    owner.destroy_federation_execution(&federation).expect("nobody else is joined");
}
