//! Shared bootstrap helpers for integration tests (not a test binary itself).
#![allow(
    dead_code,
    reason = "not every integration test binary calls every shared helper"
)]

use crowd_vs_cash::config::AppConfig;
use crowd_vs_cash::db::Db;
use crowd_vs_cash::service::CvcService;
use crowd_vs_cash::sources::SourceClients;

pub(crate) async fn db() -> Db {
    Db::open_in_memory().await.unwrap()
}

pub(crate) async fn svc() -> (CvcService, Db) {
    let db = db().await;
    (svc_with_db(db.clone()), db)
}

pub(crate) fn svc_with_db(db: Db) -> CvcService {
    svc_with_config(AppConfig::default(), db)
}

pub(crate) fn svc_with_config(config: AppConfig, db: Db) -> CvcService {
    let clients = SourceClients::new(&config).unwrap();
    CvcService::from_parts(config, db, clients)
}
