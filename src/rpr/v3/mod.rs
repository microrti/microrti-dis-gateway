//! The RPR FOM 3.0 (SISO-STD-001.1-2025): what it changes from the RPR FOM 2.0.
//!
//! * [`entity`]: the attributes of entities as one typed view;
//! * [`appearance`]: those that carry the DIS appearance and capabilities;
//! * [`parameters`]: their articulated and attached parts, separation and associations;
//! * [`names`]: the attributes version 2.0 does not have, or has elsewhere;
//! * [`datatypes`]: the datatypes whose octets differ;
//! * [`warfare`]: the interactions of fires and detonations;
//! * [`radio`]: the radios, their receivers and their signals;
//! * [`tag`]: the user-supplied tag, which gives a date.
//!
//! The two versions share the names of classes and attributes but not their octets: a federation execution
//! uses one or the other, which the gateway takes from the FOM of the federation execution it joins.

pub mod appearance;
pub mod datatypes;
pub mod entity;
pub mod names;
pub mod parameters;
pub mod radio;
pub mod tag;
pub mod warfare;
