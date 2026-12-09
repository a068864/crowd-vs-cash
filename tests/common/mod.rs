//! Shared bootstrap helpers for integration tests (not a test binary itself).

use crowd_vs_cash::config::AppConfig;
use crowd_vs_cash::db::Db;
use crowd_vs_cash::service::CvcService;
use crowd_vs_cash::sources::SourceClients;

#[allow(dead_code)] // not every test binary needs a database-only bootstrap
pub async fn db() -> Db {
    Db::open_in_memory().await.unwrap()
}

#[allow(dead_code)] // not every test binary builds a service
pub async fn svc() -> (CvcService, Db) {
    let db = db().await;
    (svc_with_db(db.clone()), db)
}

#[allow(dead_code)] // not every test binary builds a service
pub fn svc_with_db(db: Db) -> CvcService {
    svc_with_config(AppConfig::default(), db)
}

#[allow(dead_code)] // not every test binary builds a service
pub fn svc_with_config(config: AppConfig, db: Db) -> CvcService {
    let clients = SourceClients::new(&config).unwrap();
    CvcService::from_parts(config, db, clients)
}
