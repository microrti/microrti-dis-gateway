//! The version of the RPR FOM: the gateway refuses a federation execution on version 3.0, whose names it
//! would find and whose datatypes it would write wrong, and leaves nothing behind.

use std::sync::Arc;

use microrti_client::embedded::{EmbeddedRti, RtiConfig};
use microrti_client::{CallbackFn, CallbackModel, FomModule, ResignAction};
use microrti_dis_gateway::app::{AmbassadorFactory, Gateway};

use crate::common::{Harness, TempFile, config, test_fom_file, unique};

/// What a module of [`rpr_3_module`] holds beside the attributes both versions have.
#[derive(Clone, Copy)]
enum Mark {
    Interaction,
    Attribute,
}

/// A module with the names both versions of the RPR FOM have and the gateway cannot work without, and one
/// name of version 3.0 only. Like the gateway's test module it holds nothing else of the RPR FOM.
fn rpr_3_module(mark: Mark) -> String {
    let attribute = |name: &str| {
        format!(
            "<attribute><name>{name}</name><dataType>HLAopaqueData</dataType>\
             <updateType>Conditional</updateType><updateCondition>NA</updateCondition>\
             <ownership>DivestAcquire</ownership><sharing>PublishSubscribe</sharing>\
             <transportation>HLAbestEffort</transportation><order>Receive</order></attribute>"
        )
    };
    let entity: String = ["EntityType", "EntityIdentifier", "Spatial"].map(attribute).concat();
    let (physical, interactions) = match mark {
        Mark::Attribute => (attribute("VariableParametersArray"), String::new()),
        Mark::Interaction => {
            let class = |name: &str, inside: &str| {
                format!(
                    "<interactionClass><name>{name}</name><sharing>PublishSubscribe</sharing>\
                     <transportation>HLAbestEffort</transportation><order>Receive</order>{inside}</interactionClass>"
                )
            };
            let fire = class("Fire", &class("WeaponFire", ""));
            (
                String::new(),
                format!(
                    "<interactions><interactionClass><name>HLAinteractionRoot</name>{fire}</interactionClass></interactions>"
                ),
            )
        }
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <objectModel xmlns=\"http://standards.ieee.org/IEEE1516-2025\"><modelIdentification>\
         <name>DIS gateway version test module</name><type>FOM</type><version>1.0</version>\
         <description>Names of the RPR FOM 3.0 with opaque datatypes</description></modelIdentification>\
         <objects><objectClass><name>HLAobjectRoot</name>\
         <objectClass><name>BaseEntity</name><sharing>PublishSubscribe</sharing>{entity}\
         <objectClass><name>PhysicalEntity</name><sharing>PublishSubscribe</sharing>{physical}</objectClass>\
         </objectClass></objectClass></objects>{interactions}</objectModel>"
    )
}

/// Starts a gateway with the modules `files`, which it must refuse, and says why it did.
pub async fn refusal(embedded: &EmbeddedRti, federation: &str, files: Vec<String>, create: bool) -> String {
    let factory_rti = embedded.clone();
    let factory: AmbassadorFactory = Arc::new(move || factory_rti.ambassador());
    let mut config = config(federation, &test_fom_file(), "127.0.0.1:9".parse().expect("an address"));
    config.hla.fom_modules = files;
    config.hla.create_federation = create;
    let error = Gateway::start(config, factory).await.expect_err("the gateway refuses the RPR FOM 3.0");
    format!("{error:#}")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_rpr_fom_3_is_refused_and_the_federation_created_for_it_is_gone() {
    for (mark, name) in [
        (Mark::Interaction, "HLAinteractionRoot.Fire.WeaponFire"),
        (Mark::Attribute, "HLAobjectRoot.BaseEntity.PhysicalEntity.VariableParametersArray"),
    ] {
        let embedded = EmbeddedRti::new(RtiConfig::default());
        let federation = unique("rpr3");
        let module = TempFile::new("rpr-3-names.xml", &rpr_3_module(mark));
        let reason = refusal(&embedded, &federation, vec![module.0.display().to_string()], true).await;
        for part in [name, "RPR FOM 3.0", "RPR FOM 2.0 only", "hla.fom_modules", &federation] {
            assert!(reason.contains(part), "{part:?} is not in the message: {reason}");
        }
        // The same federation execution name with the right modules works at once: nothing of the refused
        // one is left in the RTI.
        let harness = Harness::start_on(embedded, &federation, |_| {}).await;
        harness.federate();
        harness.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_federation_on_the_rpr_fom_3_is_left_as_it_was() {
    let embedded = EmbeddedRti::new(RtiConfig::default());
    let federation = unique("rpr3");
    let owner = embedded.ambassador();
    owner.connect(CallbackFn::new(|_| Ok(())), CallbackModel::Immediate).expect("connect");
    let module = rpr_3_module(Mark::Interaction);
    owner
        .create_federation_execution_with_modules(
            &federation,
            &[FomModule::content("Three.xml", module.clone())],
        )
        .expect("create");
    let file = TempFile::new("rpr-3-names.xml", &module);
    for create in [true, false] {
        let reason = refusal(&embedded, &federation, vec![file.0.display().to_string()], create).await;
        assert!(reason.contains("RPR FOM 3.0"), "{reason}");
    }
    // Still there, without the gateway: its owner joins it, and destroys it once it has left.
    owner.join_federation_execution("owner", &federation).expect("join");
    owner.resign_federation_execution(ResignAction::NoAction).expect("resign");
    owner.destroy_federation_execution(&federation).expect("nobody else is joined");
}
