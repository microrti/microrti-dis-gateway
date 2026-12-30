//! The RPR FOM 3.0 (SISO-STD-001.1-2025): what it changes from the RPR FOM 2.0.
//!
//! * [`names`]: the attributes version 2.0 does not have, or has elsewhere;
//! * [`datatypes`]: the datatypes whose octets differ;
//! * [`tag`]: the user-supplied tag, which gives a date.
//!
//! The two versions share the names of classes and attributes but not their octets: a federation execution
//! uses one or the other, and the gateway does not run on version 3.0 yet.

pub mod datatypes;
pub mod names;
pub mod tag;
