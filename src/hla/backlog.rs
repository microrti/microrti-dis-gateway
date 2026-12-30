//! The commands waiting for the RTI, in order, with the updates of each object merged.

use std::collections::{BTreeMap, VecDeque};

use microrti_client::Bytes;

use crate::bridge::{HlaCommand, ObjectKey};
use crate::rpr::AttributeValues;

/// At most this many interactions wait; those that come after them are dropped.
const MAX_WAITING_INTERACTIONS: usize = 10_000;

/// A step: a command, or the merged update of an object, at the place of its first one.
enum Step {
    Command(HlaCommand),
    Update(ObjectKey),
}

/// When the RTI is slower than DIS, or takes nothing because the federation execution is being saved or
/// restored, the updates of an object that wait are merged (the latest value of each attribute wins)
/// instead of being queued without end. The order of everything else is kept.
#[derive(Default)]
pub(super) struct Backlog {
    steps: VecDeque<Step>,
    updates: BTreeMap<ObjectKey, (AttributeValues, Bytes)>,
    interactions: usize,
}

impl Backlog {
    /// Adds a command; false when it is an interaction too many, which is dropped.
    pub(super) fn push(&mut self, command: HlaCommand) -> bool {
        match command {
            HlaCommand::Update { key, values, tag } => match self.updates.get_mut(&key) {
                Some((merged, merged_tag)) => {
                    merged.extend(values);
                    *merged_tag = tag;
                }
                None => {
                    self.updates.insert(key, (values, tag));
                    self.steps.push_back(Step::Update(key));
                }
            },
            // The key of a deleted object is not used again: its update has nothing left to say.
            HlaCommand::Delete { key } => {
                if self.updates.remove(&key).is_some() {
                    self.steps.retain(|step| !matches!(step, Step::Update(waiting) if *waiting == key));
                }
                self.steps.push_back(Step::Command(HlaCommand::Delete { key }));
            }
            HlaCommand::Send { .. } if self.interactions >= MAX_WAITING_INTERACTIONS => return false,
            command => {
                if matches!(command, HlaCommand::Send { .. }) {
                    self.interactions += 1;
                }
                self.steps.push_back(Step::Command(command));
            }
        }
        true
    }

    /// Takes the oldest command.
    pub(super) fn pop(&mut self) -> Option<HlaCommand> {
        match self.steps.pop_front()? {
            Step::Command(command) => {
                if matches!(command, HlaCommand::Send { .. }) {
                    self.interactions = self.interactions.saturating_sub(1);
                }
                Some(command)
            }
            Step::Update(key) => {
                self.updates.remove(&key).map(|(values, tag)| HlaCommand::Update { key, values, tag })
            }
        }
    }

    /// The commands waiting.
    pub(super) fn len(&self) -> usize {
        self.steps.len()
    }
}
