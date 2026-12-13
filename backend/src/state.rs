use crate::config::Config;
use crate::mailer::Mailer;
use crate::trae::TraeClient;
use mongodb::Database;
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub db: Database,
    pub cfg: Arc<Config>,
    pub mailer: Arc<Mailer>,
    pub trae: Arc<TraeClient>,
    pub http: reqwest::Client,
}
