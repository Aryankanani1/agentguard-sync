//! One test suite, run against every `Store` implementation (T1.8, FR-S16).

use crate::apply::Rejection;
use crate::model::{CommitRequest, Field, Mode, Op, Snapshot, Value};
use crate::store::{Store, StoreError};
use serde_json::json;
use std::collections::BTreeMap;

macro_rules! store_contract {
    ($module:ident, $store:ty) => {
        mod $module {
            use super::*;

            fn make(incarnation: u64) -> $store {
                <$store>::new(incarnation)
            }

            include!("contract_cases.rs");
        }
    };
}

store_contract!(arcswap, crate::store::arcswap::ArcSwapStore);
store_contract!(mutex, crate::store::mutex::MutexStore);
