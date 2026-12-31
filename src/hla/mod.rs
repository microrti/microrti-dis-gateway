//! The federate: the gateway's side of the federation, on `microrti-client`.
//!
//! [`Federate::start`] connects, creates the federation execution if asked to, joins, resolves the
//! handles of the RPR FOM classes ([`HandleTable`]), publishes and subscribes. From then on:
//!
//! * the callbacks of the RTI arrive on a thread of the RTI ambassador (immediate callback model); they
//!   are turned into [`HlaEvent`]s named by the RPR FOM and sent to the gateway's loop. Callbacks produced
//!   by this federate itself are dropped (third layer of the anti-echo defence, whatever the RTI does);
//! * the core's [`HlaCommand`]s are carried out in order by a worker thread, because services block until
//!   the RTI answers. When the RTI is slower than DIS, the worker merges the pending updates of each
//!   object (the latest value of each attribute wins) instead of queueing them without end;
//! * what the federation asks of all its federates is answered in the callback itself, which 12.8 allows,
//!   so that the gateway keeps nobody waiting, whatever its worker is doing:
//!   a synchronization point is achieved as soon as it is announced (4.16, 4.17); a federation save and a
//!   federation restoration are declined (4.22, 4.31), because the gateway keeps no state to restore: they
//!   fail at once instead of never ending. While they last the RTI refuses most services (4.20, 4.29): the
//!   commands wait, and are carried out after.

mod backlog;
mod counters;
mod producers;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use microrti_client::{
    AttributeHandle, AttributeHandleSet, AttributeHandleValueMap, Callback, CallbackFn, CallbackModel,
    Credentials, ExceptionKind, FederateHandle, FomModule, InteractionClassHandle, ObjectClassHandle,
    ObjectInstanceHandle, ParameterHandle, ParameterHandleValueMap, ResignAction, RtiAmbassador,
    RtiConfiguration, RtiError, WeakRtiAmbassador,
};
use microrti_encoding::HLAoctet;
use tracing::{debug, info, warn};

use backlog::Backlog;
pub use counters::{FederateCounters, FederateStats};
use producers::{Producers, Release};

use crate::bridge::{HlaCommand, HlaEvent, ObjectKey};
use crate::rpr::encoding::from_bytes;
use crate::rpr::names::{RPR_FOM_3_ATTRIBUTE, RPR_FOM_3_INTERACTION, attributes_of};
use crate::rpr::{
    AttributeName, AttributeValues, InteractionClass, ObjectClass, ParameterValues, RprVersion, attr,
};

/// The class of the Management Object Model that says the type of each federate, and its two attributes.
const MOM_FEDERATE: &str = "HLAobjectRoot.HLAmanager.HLAfederate";
const MOM_FEDERATE_ATTRIBUTES: [&str; 2] = ["HLAfederateHandle", "HLAfederateType"];

/// What the federate tells the gateway's loop.
#[derive(Clone, Debug, PartialEq)]
pub enum FromHla {
    /// An event for the core.
    Event(HlaEvent),
    /// The federate is no longer joined: connection lost, or resigned by the RTI.
    Lost(String),
}

/// Where the federate sends what it hears.
pub type EventSender = tokio::sync::mpsc::UnboundedSender<FromHla>;

/// The handles of the RPR FOM classes, attributes and parameters in the joined federation execution.
#[derive(Debug, Default)]
pub struct HandleTable {
    classes: BTreeMap<ObjectClass, ObjectClassHandle>,
    class_of_handle: BTreeMap<ObjectClassHandle, ObjectClass>,
    /// Attribute handles by object class and attribute (inherited attributes under each class).
    attributes: BTreeMap<(ObjectClass, AttributeName), AttributeHandle>,
    attribute_of_handle: BTreeMap<(ObjectClass, AttributeHandle), AttributeName>,
    interactions: BTreeMap<InteractionClass, InteractionClassHandle>,
    interaction_of_handle: BTreeMap<InteractionClassHandle, InteractionClass>,
    parameters: BTreeMap<(InteractionClass, &'static str), ParameterHandle>,
    parameter_of_handle: BTreeMap<(InteractionClass, ParameterHandle), &'static str>,
    /// What the FOM does not have.
    pub missing: Vec<String>,
}

impl HandleTable {
    /// Asks the RTI for every handle of a version of the RPR FOM. What the FOM lacks is listed in `missing`.
    pub fn resolve(rti: &RtiAmbassador, version: RprVersion) -> Self {
        let mut table = HandleTable::default();
        for &class in ObjectClass::all(version) {
            let Ok(handle) = rti.get_object_class_handle(&class.name()) else {
                table.missing.push(class.name());
                continue;
            };
            for attribute in attributes_of(version, class) {
                match rti.get_attribute_handle(&handle, attribute.name) {
                    Ok(attribute_handle) => {
                        table.attribute_of_handle.insert((class, attribute_handle.clone()), attribute);
                        table.attributes.insert((class, attribute), attribute_handle);
                    }
                    Err(_) if class == attribute.class => {
                        table.missing.push(format!("{}.{}", class.name(), attribute.name))
                    }
                    Err(_) => {}
                }
            }
            table.class_of_handle.insert(handle.clone(), class);
            table.classes.insert(class, handle);
        }
        for &class in InteractionClass::all(version) {
            let name = class.name(version);
            let Ok(handle) = rti.get_interaction_class_handle(name) else {
                table.missing.push(name.to_owned());
                continue;
            };
            for &parameter in class.parameters(version) {
                match rti.get_parameter_handle(&handle, parameter) {
                    Ok(parameter_handle) => {
                        table.parameter_of_handle.insert((class, parameter_handle.clone()), parameter);
                        table.parameters.insert((class, parameter), parameter_handle);
                    }
                    Err(_) => table.missing.push(format!("{name}.{parameter}")),
                }
            }
            table.interaction_of_handle.insert(handle.clone(), class);
            table.interactions.insert(class, handle);
        }
        table
    }

    /// Whether the classes the gateway cannot work without are there.
    pub fn check_essentials(&self) -> Result<()> {
        for class in [ObjectClass::BaseEntity, ObjectClass::PhysicalEntity] {
            if !self.classes.contains_key(&class) {
                bail!(
                    "the FOM has no object class {}: give the gateway the modules of the RPR FOM, 2.0 or 3.0",
                    class.name()
                );
            }
        }
        for attribute in [attr::ENTITY_TYPE, attr::ENTITY_IDENTIFIER, attr::SPATIAL] {
            if !self.attributes.contains_key(&(ObjectClass::BaseEntity, attribute)) {
                bail!(
                    "the FOM has no attribute {attribute}: give the gateway the modules of the RPR FOM, 2.0 or 3.0"
                );
            }
        }
        Ok(())
    }

    /// The handle of a class.
    pub fn class(&self, class: ObjectClass) -> Option<&ObjectClassHandle> {
        self.classes.get(&class)
    }

    /// The class of a handle: the class itself, or the closest known ancestor is not looked for (the
    /// gateway subscribes to every class it knows, so the RTI discovers objects as one of them).
    pub fn class_of(&self, handle: &ObjectClassHandle) -> Option<ObjectClass> {
        self.class_of_handle.get(handle).copied()
    }

    /// The handles of the attributes of a class the FOM has.
    pub fn attributes_of_class(&self, class: ObjectClass) -> AttributeHandleSet {
        self.attributes.iter().filter(|((c, _), _)| *c == class).map(|(_, handle)| handle.clone()).collect()
    }

    /// Values by attribute to values by handle, for an object of `class`; attributes the FOM lacks are
    /// dropped.
    pub fn to_handles(&self, class: ObjectClass, values: &AttributeValues) -> AttributeHandleValueMap {
        values
            .iter()
            .filter_map(|(name, value)| {
                self.attributes.get(&(class, *name)).map(|handle| (handle.clone(), value.clone()))
            })
            .collect()
    }

    /// Values by handle to values by attribute, for an object of `class`; unknown handles are dropped.
    pub fn to_names(&self, class: ObjectClass, values: &AttributeHandleValueMap) -> AttributeValues {
        values
            .iter()
            .filter_map(|(handle, value)| {
                self.attribute_of_handle.get(&(class, handle.clone())).map(|name| (*name, value.clone()))
            })
            .collect()
    }

    /// Attribute handles to attributes, for an object of `class`.
    pub fn attribute_names(&self, class: ObjectClass, handles: &AttributeHandleSet) -> Vec<AttributeName> {
        handles
            .iter()
            .filter_map(|handle| self.attribute_of_handle.get(&(class, handle.clone())).copied())
            .collect()
    }

    /// The handle of an interaction class.
    pub fn interaction(&self, class: InteractionClass) -> Option<&InteractionClassHandle> {
        self.interactions.get(&class)
    }

    /// The interaction class of a handle.
    pub fn interaction_of(&self, handle: &InteractionClassHandle) -> Option<InteractionClass> {
        self.interaction_of_handle.get(handle).copied()
    }

    /// Parameter values by name to values by handle.
    pub fn parameters_to_handles(
        &self,
        class: InteractionClass,
        values: &ParameterValues,
    ) -> ParameterHandleValueMap {
        values
            .iter()
            .filter_map(|(name, value)| {
                self.parameters.get(&(class, *name)).map(|handle| (handle.clone(), value.clone()))
            })
            .collect()
    }

    /// Parameter values by handle to values by name.
    pub fn parameters_to_names(
        &self,
        class: InteractionClass,
        values: &ParameterHandleValueMap,
    ) -> ParameterValues {
        values
            .iter()
            .filter_map(|(handle, value)| {
                self.parameter_of_handle.get(&(class, handle.clone())).map(|name| (*name, value.clone()))
            })
            .collect()
    }
}

/// The version of the RPR FOM of the joined federation execution: 3.0 when it has a name that only 3.0 has.
fn rpr_fom_version(rti: &RtiAmbassador) -> RprVersion {
    let (class, attribute) = RPR_FOM_3_ATTRIBUTE;
    let has_3 = rti.get_interaction_class_handle(RPR_FOM_3_INTERACTION).is_ok()
        || rti
            .get_object_class_handle(&class.name())
            .is_ok_and(|handle| rti.get_attribute_handle(&handle, attribute).is_ok());
    if has_3 { RprVersion::V3 } else { RprVersion::V2 }
}

/// How to connect and join.
#[derive(Clone, Debug)]
pub struct JoinOptions {
    /// The RTI configuration (address, settings); `None`: the ambassador's default.
    pub configuration: Option<RtiConfiguration>,
    /// Credentials, if the RTI requires them.
    pub credentials: Option<Credentials>,
    /// The federation execution.
    pub federation: String,
    /// The federate name.
    pub federate_name: String,
    /// The federate type.
    pub federate_type: String,
    /// The FOM modules.
    pub fom_modules: Vec<FomModule>,
    /// Whether to create the federation execution when it does not exist.
    pub create: bool,
    /// How long to wait for the reservation of an object instance name.
    pub name_reservation_timeout: Duration,
    /// How long a service may wait for the RTI.
    pub call_timeout: Duration,
    /// On the RPR FOM 3.0, the federate types whose objects and interactions never go to DIS, because a gateway
    /// brought them from there. Empty: all goes.
    pub gateway_federate_types: BTreeSet<String>,
}

/// A FOM module named in the configuration: a URL (`file:`, `http:`, `https:`) or a file path.
pub fn fom_module(reference: &str) -> FomModule {
    let lower = reference.to_ascii_lowercase();
    if ["file:", "http:", "https:"].iter().any(|scheme| lower.starts_with(scheme)) {
        FomModule::url(reference)
    } else {
        FomModule::file(reference)
    }
}

/// How long to wait before a service refused for now is tried again.
const PAUSE: Duration = Duration::from_millis(50);

/// How long to wait before joining is tried again while the federation execution is saved or restored.
const JOIN_PAUSE: Duration = Duration::from_millis(500);

/// How often the log says that joining still waits.
const JOIN_REMINDER: Duration = Duration::from_secs(30);

/// Whether the RTI refused a service because the federation execution is being saved or restored: the same
/// service will be accepted after.
fn refused_for_now(error: &RtiError) -> bool {
    matches!(error.kind, ExceptionKind::SaveInProgress | ExceptionKind::RestoreInProgress)
}

/// What the callbacks and the worker share.
struct Shared {
    /// For the services invoked in the callbacks; it does not keep the connection alive.
    rti: WeakRtiAmbassador,
    table: OnceLock<HandleTable>,
    own: OnceLock<microrti_client::FederateHandle>,
    events: EventSender,
    /// The version of the RPR FOM of the federation execution.
    version: OnceLock<RprVersion>,
    /// Who produced what, when it matters.
    gate: OnceLock<Gate>,
    /// Classes of the objects discovered.
    discovered: Mutex<BTreeMap<ObjectInstanceHandle, ObjectClass>>,
    /// Classes of the objects this federate registered.
    registered: Mutex<BTreeMap<ObjectInstanceHandle, ObjectClass>>,
    reservations: Mutex<Sender<(String, bool)>>,
    lost: AtomicBool,
    /// The federate is stopping: the worker drops the commands left (resigning deletes the objects).
    stopping: AtomicBool,
    /// From Initiate Federate Save (4.20) to Federation Saved (4.23).
    saving: AtomicBool,
    /// From Federation Restore Begun (4.29) to Federation Restored (4.32).
    restoring: AtomicBool,
    /// Synchronization points announced that could not be achieved because of a save or a restoration.
    late_points: Mutex<BTreeSet<String>>,
    counters: FederateCounters,
}

impl Shared {
    /// Hands on what the gate releases, and counts what it drops.
    fn release(&self, release: Release) {
        if release.dropped > 0 {
            self.counters.held_dropped(release.dropped);
        }
        for event in release.events {
            self.send(event);
        }
    }

    fn send(&self, event: HlaEvent) {
        // The loop only goes away when the gateway is ending: nobody is left to tell.
        let _ = self.events.send(FromHla::Event(event));
    }

    fn lose(&self, reason: String) {
        if !self.lost.swap(true, Ordering::SeqCst) {
            let _ = self.events.send(FromHla::Lost(reason));
        }
    }

    fn is_own(&self, producer: &FederateHandle) -> bool {
        self.own.get() == Some(producer)
    }

    /// Whether the federate must provide nothing to the federation for now (4.20, 4.29).
    fn held(&self) -> bool {
        self.saving.load(Ordering::SeqCst) || self.restoring.load(Ordering::SeqCst)
    }

    /// Whether the session is over, or the gateway is: nothing is worth waiting for any more.
    fn ending(&self) -> bool {
        self.stopping.load(Ordering::SeqCst) || self.lost.load(Ordering::SeqCst) || self.events.is_closed()
    }

    /// Reports a failed service (the first ten, then one in a thousand).
    fn service_failed(&self, what: &str, error: &RtiError) {
        let failures = self.counters.service_failed();
        if failures <= 10 || failures.is_multiple_of(1000) {
            warn!(failures, "{what} failed: {error}");
        }
    }

    /// Takes in a callback about the instances of the Management Object Model; whether it was one.
    fn management(&self, gate: &Gate, callback: &Callback) -> bool {
        let mut federates = gate.federates.lock().unwrap_or_else(PoisonError::into_inner);
        match callback {
            Callback::DiscoverObjectInstance { object_instance, object_class, .. }
                if *object_class == gate.class =>
            {
                federates.insert(object_instance.clone(), (None, None));
                // A federate says its type when asked: each is, whether it joined before the gateway or after.
                if let Some(rti) = self.rti.upgrade()
                    && let Err(error) =
                        rti.request_instance_attribute_value_update(object_instance, &gate.attributes(), b"")
                {
                    self.service_failed("Request Attribute Value Update of a federate", &error);
                }
                true
            }
            Callback::ReflectAttributeValues { object_instance, attribute_values, .. }
            | Callback::ReflectAttributeValuesWithTime { object_instance, attribute_values, .. } => {
                let Some((handle, federate_type)) = federates.get_mut(object_instance) else { return false };
                if let Some(octets) = attribute_values.get(&gate.handle)
                    && let Ok(encoded) = from_bytes::<Vec<HLAoctet>>(octets)
                {
                    let encoded: Vec<u8> = encoded.iter().map(|octet| octet.0).collect();
                    *handle = Some(FederateHandle::from_encoded(encoded));
                }
                if let Some(octets) = attribute_values.get(&gate.federate_type)
                    && let Ok(value) = from_bytes::<String>(octets)
                {
                    *federate_type = Some(value);
                }
                if let (Some(handle), Some(federate_type)) = (handle.clone(), federate_type.as_deref()) {
                    self.release(gate.producers().learned(handle, federate_type, Instant::now()));
                }
                true
            }
            Callback::RemoveObjectInstance { object_instance, .. }
            | Callback::RemoveObjectInstanceWithTime { object_instance, .. } => {
                let Some((handle, _)) = federates.remove(object_instance) else { return false };
                if let Some(handle) = handle {
                    self.release(gate.producers().left(&handle));
                }
                true
            }
            _ => false,
        }
    }

    /// Achieves a synchronization point (4.17): the gateway has nothing to prepare, and a federation waits
    /// for all its federates.
    fn achieve(&self, label: String) {
        let Some(rti) = self.rti.upgrade() else { return };
        match rti.synchronization_point_achieved(&label, true) {
            Ok(()) => {
                self.counters.point_achieved();
                info!(label, "synchronization point achieved");
            }
            // A save or a restoration began between the announcement and the answer.
            Err(error) if refused_for_now(&error) => {
                debug!(label, "synchronization point achieved later: {error}");
                self.late_points.lock().unwrap_or_else(PoisonError::into_inner).insert(label);
            }
            Err(error) => {
                self.service_failed(&format!("Synchronization Point Achieved {label}"), &error);
            }
        }
    }

    fn decline_save(&self, label: &str) {
        self.saving.store(true, Ordering::SeqCst);
        warn!(
            label,
            "the federation is asked to save its state: this gateway keeps none and declines, the save fails"
        );
        let Some(rti) = self.rti.upgrade() else { return };
        // 4.22 is only accepted after 4.21, but an answer to 4.21 that comes too late changes nothing: without
        // 4.22 the save would never end.
        let begun = rti.federate_save_begun();
        match rti.federate_save_not_complete() {
            Ok(()) => self.counters.save_declined(),
            Err(error) => self.service_failed("Federate Save Complete", &begun.err().unwrap_or(error)),
        }
    }

    fn decline_restoration(&self, label: &str) {
        self.restoring.store(true, Ordering::SeqCst);
        warn!(
            label,
            "the federation is asked to go back to a saved state: this gateway kept none and declines, the \
             restoration fails"
        );
        let Some(rti) = self.rti.upgrade() else { return };
        match rti.federate_restore_not_complete() {
            Ok(()) => self.counters.restoration_declined(),
            Err(error) => self.service_failed("Federate Restore Complete", &error),
        }
    }

    /// Answers what the federation asks of all its federates, from the moment the gateway has joined;
    /// returns the other callbacks.
    fn coordinate(&self, callback: Callback) -> Option<Callback> {
        match callback {
            Callback::AnnounceSynchronizationPoint { synchronization_point_label, .. } => {
                self.achieve(synchronization_point_label)
            }
            Callback::InitiateFederateSave { label }
            | Callback::InitiateFederateSaveWithTime { label, .. } => self.decline_save(&label),
            Callback::FederationSaved | Callback::FederationNotSaved { .. } => {
                self.saving.store(false, Ordering::SeqCst);
                let late =
                    std::mem::take(&mut *self.late_points.lock().unwrap_or_else(PoisonError::into_inner));
                for label in late {
                    self.achieve(label);
                }
            }
            Callback::FederationRestoreBegun => self.restoring.store(true, Ordering::SeqCst),
            Callback::InitiateFederateRestore { label, .. } => self.decline_restoration(&label),
            // The state of a federate is undefined after a restoration that failed (4.31.3), and the RTI may
            // have gone back to the saved state, without the objects of the gateway: a new session has
            // neither doubt.
            Callback::FederationRestored | Callback::FederationNotRestored { .. } => self.lose(
                "the federation went through a restoration, which this gateway does not support".into(),
            ),
            other => return Some(other),
        }
        None
    }

    fn on_callback(&self, callback: Callback) {
        // Before the handles are resolved: what was pending when the gateway joined is announced at once
        // (4.16).
        let Some(callback) = self.coordinate(callback) else { return };
        if self.lost.load(Ordering::SeqCst) {
            return;
        }
        let Some(table) = self.table.get() else { return };
        let gate = self.gate.get();
        if let Some(gate) = gate
            && self.management(gate, &callback)
        {
            return;
        }
        let class_in = |map: &Mutex<BTreeMap<ObjectInstanceHandle, ObjectClass>>,
                        object: &ObjectInstanceHandle| {
            map.lock().unwrap_or_else(PoisonError::into_inner).get(object).copied()
        };
        match callback {
            Callback::DiscoverObjectInstance {
                object_instance,
                object_class,
                object_instance_name,
                producing_federate,
            } => {
                let Some(class) = table.class_of(&object_class) else { return };
                self.discovered
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(object_instance.clone(), class);
                self.send(HlaEvent::Discovered {
                    object: object_instance.clone(),
                    class,
                    name: object_instance_name,
                });
                if let Some(gate) = gate {
                    self.release(gate.producers().discovered(&object_instance, &producing_federate));
                }
            }
            Callback::ReflectAttributeValues {
                object_instance,
                attribute_values,
                user_supplied_tag,
                producing_federate,
                ..
            }
            | Callback::ReflectAttributeValuesWithTime {
                object_instance,
                attribute_values,
                user_supplied_tag,
                producing_federate,
                ..
            } => {
                if self.is_own(&producing_federate) {
                    return;
                }
                let class = class_in(&self.discovered, &object_instance);
                let Some(class) = class else { return };
                let values = table.to_names(class, &attribute_values);
                let Some(gate) = gate else {
                    let event =
                        HlaEvent::Reflected { object: object_instance, values, tag: user_supplied_tag };
                    return self.send(event);
                };
                let now = Instant::now();
                let mut producers = gate.producers();
                let tag = user_supplied_tag;
                self.release(producers.reflected(&producing_federate, object_instance, values, tag, now));
            }
            Callback::RemoveObjectInstance { object_instance, .. }
            | Callback::RemoveObjectInstanceWithTime { object_instance, .. } => {
                self.discovered.lock().unwrap_or_else(PoisonError::into_inner).remove(&object_instance);
                if let Some(gate) = gate {
                    self.release(gate.producers().removed(&object_instance));
                }
                self.send(HlaEvent::Removed { object: object_instance });
            }
            Callback::ReceiveInteraction {
                interaction_class,
                parameter_values,
                user_supplied_tag,
                producing_federate,
                ..
            }
            | Callback::ReceiveInteractionWithTime {
                interaction_class,
                parameter_values,
                user_supplied_tag,
                producing_federate,
                ..
            } => {
                if self.is_own(&producing_federate) {
                    return;
                }
                let Some(class) = table.interaction_of(&interaction_class) else { return };
                let values = table.parameters_to_names(class, &parameter_values);
                let tag = user_supplied_tag;
                let Some(gate) = gate else {
                    return self.send(HlaEvent::Received { class, values, tag });
                };
                let now = Instant::now();
                let mut producers = gate.producers();
                self.release(producers.received(&producing_federate, class, values, tag, now));
            }
            Callback::ProvideAttributeValueUpdate { object_instance, attributes, .. } => {
                let class = class_in(&self.registered, &object_instance);
                let Some(class) = class else { return };
                let attributes = table.attribute_names(class, &attributes);
                self.send(HlaEvent::ProvideUpdate { object: object_instance, attributes });
            }
            Callback::ObjectInstanceNameReservationSucceeded { object_instance_name } => {
                let _ = self
                    .reservations
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .send((object_instance_name, true));
            }
            Callback::ObjectInstanceNameReservationFailed { object_instance_name } => {
                let _ = self
                    .reservations
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .send((object_instance_name, false));
            }
            Callback::ConnectionLost { fault_description } => {
                self.lose(format!("connection lost: {fault_description}"))
            }
            Callback::FederateResigned { reason_for_resign_description } => {
                self.lose(format!("resigned by the RTI: {reason_for_resign_description}"))
            }
            _ => {}
        }
    }
}

/// The handle and the type an instance of `HLAfederate` has said.
type FederateSaid = (Option<FederateHandle>, Option<String>);

/// What the federate keeps to tell the gateways from the other federates: the instances of the Management Object
/// Model that say their types, and what waits for them.
struct Gate {
    class: ObjectClassHandle,
    handle: AttributeHandle,
    federate_type: AttributeHandle,
    /// What each instance has said so far.
    federates: Mutex<BTreeMap<ObjectInstanceHandle, FederateSaid>>,
    producers: Mutex<Producers>,
}

impl Gate {
    fn resolve(rti: &RtiAmbassador, gateway_types: BTreeSet<String>) -> Result<Gate> {
        let context = "cannot read the Management Object Model";
        let class = rti.get_object_class_handle(MOM_FEDERATE).context(context)?;
        let [handle, federate_type] = MOM_FEDERATE_ATTRIBUTES;
        let handle = rti.get_attribute_handle(&class, handle).context(context)?;
        let federate_type = rti.get_attribute_handle(&class, federate_type).context(context)?;
        Ok(Gate {
            class,
            handle,
            federate_type,
            federates: Mutex::new(BTreeMap::new()),
            producers: Mutex::new(Producers::new(gateway_types)),
        })
    }

    fn attributes(&self) -> AttributeHandleSet {
        [self.handle.clone(), self.federate_type.clone()].into_iter().collect()
    }

    fn producers(&self) -> std::sync::MutexGuard<'_, Producers> {
        self.producers.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The joined federate.
pub struct Federate {
    rti: RtiAmbassador,
    shared: Arc<Shared>,
    commands: Option<Sender<HlaCommand>>,
    worker: Option<JoinHandle<()>>,
    federation: String,
}

impl std::fmt::Debug for Federate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Federate").field("federation", &self.federation).finish_non_exhaustive()
    }
}

impl Federate {
    /// Connects `rti`, creates the federation execution if asked to, joins, publishes, subscribes and
    /// starts the worker. Events go to `events`. Joining waits for the end of a save or a restoration in
    /// progress, unless the receiver of `events` goes away.
    pub fn start(rti: RtiAmbassador, options: &JoinOptions, events: EventSender) -> Result<Federate> {
        Self::start_counting(rti, options, events, FederateCounters::default())
    }

    /// [`Federate::start`] with counters the caller keeps, such as those of an earlier session.
    pub fn start_counting(
        rti: RtiAmbassador,
        options: &JoinOptions,
        events: EventSender,
        counters: FederateCounters,
    ) -> Result<Federate> {
        let (reservation_sender, reservations) = mpsc::channel();
        let shared = Arc::new(Shared {
            rti: rti.downgrade(),
            table: OnceLock::new(),
            own: OnceLock::new(),
            events,
            version: OnceLock::new(),
            gate: OnceLock::new(),
            discovered: Mutex::new(BTreeMap::new()),
            registered: Mutex::new(BTreeMap::new()),
            reservations: Mutex::new(reservation_sender),
            lost: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            saving: AtomicBool::new(false),
            restoring: AtomicBool::new(false),
            late_points: Mutex::new(BTreeSet::new()),
            counters,
        });
        let callbacks = Arc::clone(&shared);
        let federate = CallbackFn::new(move |callback: Callback| {
            callbacks.on_callback(callback);
            Ok(())
        });
        let connected = match (&options.configuration, &options.credentials) {
            (Some(configuration), Some(credentials)) => rti.connect_with_configuration_and_credentials(
                federate,
                CallbackModel::Immediate,
                configuration,
                credentials,
            ),
            (Some(configuration), None) => {
                rti.connect_with_configuration(federate, CallbackModel::Immediate, configuration)
            }
            (None, Some(credentials)) => {
                rti.connect_with_credentials(federate, CallbackModel::Immediate, credentials)
            }
            (None, None) => rti.connect(federate, CallbackModel::Immediate),
        };
        connected.context("cannot connect to the RTI")?;
        match Self::join(&rti, &shared, options) {
            Ok(()) => {}
            Err(error) => {
                let _ = rti.disconnect();
                return Err(error);
            }
        }
        let (commands, queue) = mpsc::channel();
        let worker_rti = rti.clone();
        let worker_shared = Arc::clone(&shared);
        let timeout = options.name_reservation_timeout;
        let worker = std::thread::Builder::new()
            .name("hla-worker".to_owned())
            .spawn(move || Worker::new(worker_rti, worker_shared, queue, reservations, timeout).run())
            .context("cannot start the worker thread")?;
        Ok(Federate {
            rti,
            shared,
            commands: Some(commands),
            worker: Some(worker),
            federation: options.federation.clone(),
        })
    }

    /// Joins, once the federation execution is neither saved nor restored: nobody joins meanwhile (4.11.5).
    fn join(rti: &RtiAmbassador, shared: &Shared, options: &JoinOptions) -> Result<()> {
        let mut reminder = Instant::now();
        loop {
            let error = match Self::try_join(rti, shared, options) {
                Err(error)
                    if shared.own.get().is_none()
                        && error.downcast_ref::<RtiError>().is_some_and(refused_for_now) =>
                {
                    error
                }
                joined_or_not => return joined_or_not,
            };
            shared.counters.join_deferred();
            if Instant::now() >= reminder {
                warn!("the gateway waits to join: {error:#}");
                reminder = Instant::now() + JOIN_REMINDER;
            }
            let again = Instant::now() + JOIN_PAUSE;
            while Instant::now() < again {
                if shared.ending() {
                    return Err(error);
                }
                std::thread::sleep(PAUSE);
            }
        }
    }

    fn try_join(rti: &RtiAmbassador, shared: &Shared, options: &JoinOptions) -> Result<()> {
        let mut created = false;
        if options.create {
            match rti.create_federation_execution_with_modules(&options.federation, &options.fom_modules) {
                Ok(()) => {
                    created = true;
                    info!(federation = options.federation, "federation execution created");
                }
                Err(error) if error.kind == ExceptionKind::FederationExecutionAlreadyExists => {}
                Err(error) => {
                    return Err(anyhow!(error))
                        .context(format!("cannot create federation execution {}", options.federation));
                }
            }
        }
        let modules: &[FomModule] = if created { &[] } else { &options.fom_modules };
        let entered = Self::enter(rti, shared, options, modules);
        if entered.is_err() {
            // Nothing stays behind: a federation execution created here with a FOM the gateway refuses would
            // be there at its next start, with the right modules.
            if rti.is_joined() {
                let _ = rti.resign_federation_execution(ResignAction::DeleteObjectsThenDivest);
            }
            if created {
                let _ = rti.destroy_federation_execution(&options.federation);
            }
        }
        entered
    }

    /// Joins, checks the FOM, publishes and subscribes.
    fn enter(
        rti: &RtiAmbassador,
        shared: &Shared,
        options: &JoinOptions,
        modules: &[FomModule],
    ) -> Result<()> {
        let joined = rti
            .join_federation_execution_with_name_and_modules(
                &options.federate_name,
                &options.federate_type,
                &options.federation,
                modules,
            )
            .with_context(|| {
                format!(
                    "cannot join federation execution {} as {}",
                    options.federation, options.federate_name
                )
            })?;
        let _ = shared.own.set(joined.federate_handle);
        let version = rpr_fom_version(rti);
        let _ = shared.version.set(version);
        let table = HandleTable::resolve(rti, version);
        table.check_essentials()?;
        if !table.missing.is_empty() {
            warn!(missing = ?table.missing, "the FOM lacks parts of the {version}: they are not translated");
        }
        // Before subscribing: the RTI discovers the objects that exist already as soon as the subscription
        // is made, on the callback thread, and the callbacks need the table.
        let _ = shared.table.set(table);
        let Some(table) = shared.table.get() else { bail!("the handle table is not set") };
        // Before the RPR classes, so that the types of the federates there already tend to be known when their
        // objects are discovered; what comes first is held.
        if version == RprVersion::V3 && !options.gateway_federate_types.is_empty() {
            let gate = Gate::resolve(rti, options.gateway_federate_types.clone())?;
            let _ = shared.gate.set(gate);
            let Some(gate) = shared.gate.get() else { bail!("the gate is not set") };
            let attributes = gate.attributes();
            Self::when_allowed(shared, || rti.subscribe_object_class_attributes(&gate.class, &attributes))
                .context("cannot subscribe to the types of the federates")?;
        }
        for &class in ObjectClass::all(version) {
            let Some(handle) = table.class(class) else { continue };
            let attributes = table.attributes_of_class(class);
            if attributes.is_empty() || class == ObjectClass::EmbeddedSystem {
                continue;
            }
            // Only leaf classes of the RPR FOM 3.0 have instances.
            let parent = ObjectClass::all(version).iter().any(|child| child.parent() == Some(class));
            if version == RprVersion::V2 || !parent {
                Self::when_allowed(shared, || rti.publish_object_class_attributes(handle, &attributes))
                    .with_context(|| format!("cannot publish {}", class.name()))?;
            }
            Self::when_allowed(shared, || rti.subscribe_object_class_attributes(handle, &attributes))
                .with_context(|| format!("cannot subscribe to {}", class.name()))?;
        }
        for &class in InteractionClass::all(version) {
            let Some(handle) = table.interaction(class) else { continue };
            Self::when_allowed(shared, || rti.publish_interaction_class(handle))
                .with_context(|| format!("cannot publish {}", class.name(version)))?;
            Self::when_allowed(shared, || rti.subscribe_interaction_class(handle))
                .with_context(|| format!("cannot subscribe to {}", class.name(version)))?;
        }
        Ok(())
    }

    /// Invokes a service of the entry, again while it is refused because of a save or a restoration.
    fn when_allowed(shared: &Shared, service: impl Fn() -> Result<(), RtiError>) -> Result<(), RtiError> {
        loop {
            match service() {
                Err(error) if refused_for_now(&error) && !shared.ending() => std::thread::sleep(PAUSE),
                done => return done,
            }
        }
    }

    /// The version of the RPR FOM of the federation execution joined.
    pub fn version(&self) -> RprVersion {
        self.shared.version.get().copied().unwrap_or(RprVersion::V2)
    }

    /// Hands a command to the worker.
    pub fn send(&self, command: HlaCommand) {
        if let Some(commands) = &self.commands {
            self.shared.counters.waits();
            if commands.send(command).is_err() {
                self.shared.counters.settled(1);
            }
        }
    }

    /// Commands waiting for the RTI.
    pub fn backlog(&self) -> usize {
        usize::try_from(self.shared.counters.snapshot().waiting).unwrap_or(usize::MAX)
    }

    /// Lets the worker finish, resigns if still joined (deleting the gateway's objects), destroys the
    /// federation execution if `destroy` and nobody else is joined, and disconnects. Whatever fails is
    /// reported but does not stop the rest.
    pub fn stop(mut self, destroy: bool) -> Result<()> {
        self.shared.stopping.store(true, Ordering::SeqCst);
        self.commands.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        if self.shared.lost.load(Ordering::SeqCst) && !self.rti.is_joined() {
            self.rti.close();
            return Ok(());
        }
        let resigned = self.rti.resign_federation_execution(ResignAction::DeleteObjectsThenDivest);
        if destroy && resigned.is_ok() {
            match self.rti.destroy_federation_execution(&self.federation) {
                Ok(()) => info!(federation = self.federation, "federation execution destroyed"),
                Err(error) if error.kind == ExceptionKind::FederatesCurrentlyJoined => {}
                Err(error) => debug!("federation execution not destroyed: {error}"),
            }
        }
        let disconnected = self.rti.disconnect();
        resigned.context("Resign Federation Execution")?;
        disconnected.context("Disconnect")?;
        Ok(())
    }
}

/// The objects the worker registered.
struct Registered {
    object: ObjectInstanceHandle,
    class: ObjectClass,
}

/// Why a service had no effect.
enum Failure {
    /// The federate stops: nothing to report.
    Ending,
    /// The RTI refused it.
    Refused(RtiError),
}

/// Carries out the core's commands.
struct Worker {
    rti: RtiAmbassador,
    shared: Arc<Shared>,
    queue: Receiver<HlaCommand>,
    backlog: Backlog,
    reservations: Receiver<(String, bool)>,
    reservation_timeout: Duration,
    objects: BTreeMap<ObjectKey, Registered>,
}

impl Worker {
    fn new(
        rti: RtiAmbassador,
        shared: Arc<Shared>,
        queue: Receiver<HlaCommand>,
        reservations: Receiver<(String, bool)>,
        timeout: Duration,
    ) -> Self {
        Worker {
            rti,
            shared,
            queue,
            backlog: Backlog::default(),
            reservations,
            reservation_timeout: timeout,
            objects: BTreeMap::new(),
        }
    }

    fn table(&self) -> Option<&HandleTable> {
        self.shared.table.get()
    }

    fn run(mut self) {
        while !self.shared.ending() {
            while let Ok(command) = self.queue.try_recv() {
                self.take(command);
            }
            if let Some(command) = self.backlog.pop() {
                self.command(command);
                self.shared.counters.settled(1);
            } else if let Ok(command) = self.queue.recv() {
                self.take(command);
            } else {
                break;
            }
        }
        // The commands left are dropped: resigning deletes the objects, a new session registers them again.
        self.shared.counters.settled(self.backlog.len());
        while self.queue.recv().is_ok() {
            self.shared.counters.settled(1);
        }
    }

    /// Takes a command in: behind the others, or into the update of the same object that already waits.
    fn take(&mut self, command: HlaCommand) {
        let before = self.backlog.len();
        if !self.backlog.push(command) {
            let dropped = self.shared.counters.interaction_dropped();
            if dropped == 1 || dropped.is_multiple_of(1000) {
                warn!(dropped, "too many interactions wait for the RTI: the next ones are dropped");
            }
        }
        self.shared.counters.settled(before + 1 - self.backlog.len());
    }

    /// Takes in the commands of the next instants; false when the federate stops.
    fn pause(&mut self) -> bool {
        let end = Instant::now() + PAUSE;
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            match self.queue.recv_timeout(left) {
                Ok(command) => self.take(command),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return false,
            }
        }
        true
    }

    /// Invokes a service, once the federation execution is neither saved nor restored.
    fn call<T>(&mut self, service: impl Fn(&RtiAmbassador) -> Result<T, RtiError>) -> Result<T, Failure> {
        let mut deferred = false;
        loop {
            if !self.shared.held() {
                match service(&self.rti) {
                    // The RTI has begun, this federate has not been told yet.
                    Err(error) if refused_for_now(&error) => {}
                    answer => {
                        if deferred {
                            self.shared.counters.deferred(1 + self.backlog.len());
                            info!(
                                commands = 1 + self.backlog.len(),
                                "the commands kept back are carried out"
                            );
                        }
                        return answer.map_err(Failure::Refused);
                    }
                }
            }
            deferred = true;
            if !self.pause() {
                return Err(Failure::Ending);
            }
        }
    }

    /// Reports a failed service: a lost connection ends the session, anything else is counted and logged.
    fn fail(&mut self, what: &str, failure: Failure) {
        match failure {
            Failure::Ending => {}
            Failure::Refused(error) if error.kind == ExceptionKind::NotConnected => {
                self.shared.lose(format!("{what}: {error}"))
            }
            Failure::Refused(error) => self.shared.service_failed(what, &error),
        }
    }

    fn command(&mut self, command: HlaCommand) {
        match command {
            HlaCommand::Register { key, class, name, values, tag } => {
                self.register(key, class, &name, &values, &tag)
            }
            HlaCommand::Update { key, values, tag } => self.update(key, &values, &tag),
            HlaCommand::Delete { key } => {
                let Some(registered) = self.objects.remove(&key) else { return };
                self.shared
                    .registered
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&registered.object);
                if let Err(failure) = self.call(|rti| rti.delete_object_instance(&registered.object, b"")) {
                    self.fail("Delete Object Instance", failure);
                }
            }
            HlaCommand::Send { class, values, tag } => {
                let Some(table) = self.table() else { return };
                let Some(handle) = table.interaction(class).cloned() else { return };
                let values = table.parameters_to_handles(class, &values);
                if let Err(failure) = self.call(|rti| rti.send_interaction(&handle, &values, &tag)) {
                    self.fail(&format!("Send Interaction {class}"), failure);
                }
            }
            HlaCommand::RequestUpdate { object, class } => {
                let Some(table) = self.table() else { return };
                let attributes = table.attributes_of_class(class);
                if attributes.is_empty() {
                    return;
                }
                if let Err(failure) =
                    self.call(|rti| rti.request_instance_attribute_value_update(&object, &attributes, b""))
                {
                    self.fail("Request Attribute Value Update", failure);
                }
            }
        }
    }

    /// Reserves `name`, waiting for the answer of the RTI; false when refused or not answered in time.
    fn reserve(&mut self, name: &str) -> Result<bool, Failure> {
        // Answers to earlier reservations given up on are stale.
        while self.reservations.try_recv().is_ok() {}
        match self.call(|rti| rti.reserve_object_instance_name(name)) {
            Ok(()) => {}
            Err(Failure::Refused(error)) => {
                debug!(name, "name not reserved: {error}");
                return Ok(false);
            }
            Err(Failure::Ending) => return Err(Failure::Ending),
        }
        let deadline = Instant::now() + self.reservation_timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.reservations.recv_timeout(left) {
                Ok((answered, success)) if answered == name => return Ok(success),
                Ok(_) => continue,
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return Ok(false),
            }
        }
    }

    /// Registers an object, under `name` if the RTI grants it; the object and its name.
    fn register_object(
        &mut self,
        class: &ObjectClassHandle,
        name: &str,
    ) -> Result<(ObjectInstanceHandle, String), Failure> {
        let reserved = self.reserve(name)?;
        // A name reserved earlier by this federate (an object deleted and heard again) can be used
        // without a new reservation.
        match self.call(|rti| rti.register_object_instance_with_name(class, name)) {
            Ok(object) => return Ok((object, name.to_owned())),
            Err(Failure::Refused(error)) => {
                if reserved {
                    debug!(name, "registration with the reserved name failed: {error}");
                }
            }
            Err(Failure::Ending) => return Err(Failure::Ending),
        }
        let object = self.call(|rti| rti.register_object_instance(class))?;
        let given = self.call(|rti| rti.get_object_instance_name(&object))?;
        Ok((object, given))
    }

    fn register(
        &mut self,
        key: ObjectKey,
        class: ObjectClass,
        name: &str,
        values: &AttributeValues,
        tag: &[u8],
    ) {
        let Some(class_handle) = self.table().and_then(|table| table.class(class)).cloned() else {
            self.report_failure(key, format!("the FOM has no class {}", class.name()));
            return;
        };
        let (object, given) = match self.register_object(&class_handle, name) {
            Ok(registered) => registered,
            Err(failure) => {
                if let Failure::Refused(error) = &failure {
                    self.report_failure(key, error.to_string());
                }
                self.fail(&format!("Register Object Instance {name}"), failure);
                return;
            }
        };
        self.shared.registered.lock().unwrap_or_else(PoisonError::into_inner).insert(object.clone(), class);
        self.objects.insert(key, Registered { object: object.clone(), class });
        self.shared.send(HlaEvent::Registered { key, object, name: given });
        self.update(key, values, tag);
    }

    fn report_failure(&self, key: ObjectKey, reason: String) {
        self.shared.send(HlaEvent::RegistrationFailed { key, reason });
    }

    fn update(&mut self, key: ObjectKey, values: &AttributeValues, tag: &[u8]) {
        let Some(registered) = self.objects.get(&key) else { return };
        let Some(table) = self.table() else { return };
        let handles = table.to_handles(registered.class, values);
        if handles.is_empty() {
            return;
        }
        let object = registered.object.clone();
        if let Err(failure) = self.call(|rti| rti.update_attribute_values(&object, &handles, tag)) {
            self.fail("Update Attribute Values", failure);
        }
    }
}
